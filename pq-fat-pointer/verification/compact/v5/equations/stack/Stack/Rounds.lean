module
public import Stack.Selector
@[expose] public section
namespace RustStackIntro
open Aeneas Aeneas.Std Aeneas.Std.WP Result
open FlatProtocol
open RustReduction (value roundEquation)

structure Message where
  a : ops.F192
  b : ops.F192
  c : ops.F192
  t : ops.F192

def Message.events (m : Message) : ops.Transcript :=
  [.value m.a, .value m.b, .value m.c, .challenge m.t]

def Message.check (m : Message) (r : ops.F192) : Scalar :=
  roundEquation (value m.a) (value m.b) (value m.c) (value r)

def Message.eval (m : Message) : Scalar :=
  Algebra.poly [value m.a, value m.b, value m.c] (value m.t)

/-- One checked round consumes all three coefficients and its challenge.
A failed equality returns the unread suffix at that point. -/
def checked : List ops.F192 → List Message → Scalar →
    Option (List ops.F192 × Scalar) × List Message
  | r :: rs, m :: ms, claim =>
    if claim = m.check r then
      let (out, rest) := checked rs ms m.eval
      (out.map fun (point, final) => (m.t :: point, final), rest)
    else (none, ms)
  | [], [], claim => (some ([], claim), [])
  | _, ms, _ => (none, ms)

def outcomeMatches (s : ops.Reduction) (expected : Option (List ops.F192 × Scalar))
    (out : core.result.Result ops.Reduction SumcheckError) : Prop :=
  match expected, out with
  | none, .Err (.Round _) => True
  | some (xs, claim), .Ok t =>
    t.point.val = s.point.val ++ xs ∧ t.selector = s.selector ∧
      t.weights = s.weights ∧ value t.claim = claim
  | _, _ => False

private theorem advance (s t : ops.Reduction) (m : Message)
    (hp : t.point.val = s.point.val ++ [m.t]) (hs : t.selector = s.selector) (hw : t.weights = s.weights)
    (expected : Option (List ops.F192 × Scalar))
    (out : core.result.Result ops.Reduction SumcheckError)
    (related : outcomeMatches t expected out) :
    outcomeMatches s (expected.map fun (point, final) => (m.t :: point, final)) out := by
  cases expected with
  | none =>
    cases out with
    | Ok result => exact related
    | Err e => cases e <;> exact related
  | some data =>
    rcases data with ⟨point, final⟩
    cases out with
    | Err e => cases e <;> exact related
    | Ok result =>
      rcases related with ⟨hpoint,hselector,hweights,hclaim⟩
      exact ⟨by simp only [hpoint, hp, List.append_assoc, List.singleton_append],
        hselector.trans hs, hweights.trans hw, hclaim⟩

theorem round_run (msgs : List Message) (rs : List ops.F192) (state : ops.Reduction)
    (remaining : Usize) (tail : ops.Transcript)
    (todo : remaining.val = msgs.length)
    (count : rs.length = msgs.length)
    (selectors : state.selector.val.drop state.point.val.length = rs)
    (room : state.point.val.length + msgs.length ≤ Usize.max) :
    spec (read_sumcheck_loop1 (msgs.flatMap Message.events ++ tail) state remaining) fun (result, after) =>
      let answer := checked rs msgs (value state.claim)
      outcomeMatches state answer.1 result ∧ after = answer.2.flatMap Message.events ++ tail := by
  induction msgs generalizing rs state remaining with
  | nil =>
    have zero : remaining = 0#usize := UScalar.eq_of_val_eq todo
    have empty : rs = [] := List.length_eq_zero_iff.mp count
    subst remaining
    subst rs
    rw [read_sumcheck_loop1.eq_def]
    simp [spec_ok, empty, checked, outcomeMatches]
  | cons m ms ih =>
    cases rs with
    | nil => simp at count
    | cons r rs =>
      have nonzero : remaining ≠ 0#usize := by
        intro h
        rw [h] at todo
        contradiction
      have test : (remaining != 0#usize) = true := by simp [nonzero]
      have hi : state.point.val.length < state.selector.val.length := by
        have hsize := congrArg List.length selectors
        simp only [List.length_drop, List.length_cons] at hsize
        omega
      rw [read_sumcheck_loop1.eq_def]
      simp [test, Message.events, List.flatMap_cons, List.cons_append, ops.Transcript.next_scalar,
        ops.Transcript.sample, RustGkrLayer.ops.Transcript.next_scalar, RustGkrLayer.ops.Transcript.sample,
        bind_ok, converted, core.result.Result.Insts.CoreOpsTry.branch]
      apply spec_bind (RustReduction.round_checked state (Array.make 3#usize [m.a,m.b,m.c]) m.t hi (by
        simp only [List.length_cons] at room
        omega))
      rintro ⟨result,out⟩ h
      have head : state.selector.val[state.point.val.length] = r := by
        rw [List.drop_eq_getElem_cons hi] at selectors
        exact (List.cons.inj selectors).1
      have eval_eq : Algebra.poly [value m.a, value m.b, value m.c] (value m.t) = m.eval := rfl
      have check_eq : roundEquation (value m.a) (value m.b) (value m.c) (value r) = m.check r := rfl
      simp only [Array.make, Array.from_val, List.getElem_cons_zero, List.getElem_cons_succ,
        head, check_eq, eval_eq] at h
      by_cases good : value state.claim = m.check r
      · simp only [ite_eq_left good] at h
        obtain ⟨hs,hp,hweight,hselector,heval⟩ := h
        subst result
        simp [bind_ok]
        have enough : (1#usize).val ≤ remaining.val := by scalar_tac
        apply spec_bind (Usize.sub_spec (x := remaining) (y := 1#usize) enough)
        intro next hn
        have n_eq : next.val = ms.length := by scalar_tac
        have rs_eq : rs.length = ms.length := by simpa using count
        have next_point : out.point.val.length = state.point.val.length + 1 := by simp [hp]
        have walk : out.selector.val.drop out.point.val.length = rs := by
          rw [hselector, next_point, ← List.drop_drop, selectors]
          rfl
        have safe : out.point.val.length + ms.length ≤ Usize.max := by
          rw [next_point]
          simpa only [List.length_cons, Nat.add_assoc, Nat.add_comm, Nat.add_left_comm] using room
        apply spec_mono (ih rs out next n_eq rs_eq walk safe)
        rintro ⟨verdict, rest⟩ ⟨hm,hr⟩
        simp only [checked, ite_eq_left good, ← heval]
        generalize hanswer : checked rs ms (value out.claim) = answer at hm hr ⊢
        rcases answer with ⟨verdict',rest'⟩
        exact ⟨advance state out m hp hselector hweight _ _ hm, hr⟩
      · simp only [ite_eq_right good] at h
        obtain ⟨hr,_⟩ := h
        subst result
        simp [bind_ok, checked, good, outcomeMatches,
          core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual,
          SumcheckError.Insts.CoreConvertFromRoundError.from,
          spec_ok]

end RustStackIntro
