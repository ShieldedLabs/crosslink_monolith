module
public import RustIntro

/-!
The translated v5 prelude as a plan of primitive reader operations.
Quantifying over arbitrary state and error types keeps the first
callback error, any partially updated state and all outer Rust effects.
-/
@[expose] public section
namespace Compact.Portable.IntroPlan
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP
set_option maxHeartbeats 1000000
set_option maxRecDepth 2048

inductive Call where
  | draw (count : Nat)
  | rounds (count : Nat) (width : Usize)
  | values (width : Usize)

def plan (log high : Nat) (groups : Usize) : List Call :=
  [.draw (1 + log), .rounds log 3#usize, .rounds 14 2#usize, .values 3#usize,
   .draw 4, .values 2#usize, .draw 1, .rounds 8 2#usize, .values 64#usize,
   .draw 64, .rounds high 2#usize, .values 64#usize, .draw (log + 18),
   .rounds log 2#usize, .values 32#usize, .draw 5, .values groups, .draw 17]

abbrev Reply (S E : Type) := core.result.Result Unit E × S

variable {S E : Type} (r : RustIntro.Reader S E)

def draws : Nat → S → Result S
  | 0, s => ok s
  | n+1, s => do
    let t ← r.sample_one s
    draws n t

def thenRead (f g : S → Result (Reply S E)) (s : S) : Result (Reply S E) := do
  let (a,t) ← f s
  match a with
  | .Ok _ => g t
  | .Err _ => ok (a,t)

def rounds (w : Usize) : Nat → S → Result (Reply S E)
  | 0, s => ok (.Ok (),s)
  | n+1, s => thenRead (fun u => r.values u w) (fun t => do
      let u ← r.sample_one t
      rounds w n u) s

def follow : List Call → S → Result (Reply S E)
  | [], s => ok (.Ok (),s)
  | .draw n :: rest, s => do
    let t ← draws r n s
    follow rest t
  | .rounds n w :: rest, s => thenRead (rounds r w n) (follow rest) s
  | .values w :: rest, s => thenRead (fun u => r.values u w) (follow rest) s

private theorem found {α : Type} {x : Result α} {P : α → Prop}
    (h : spec x P) : ∃ a, x = ok a ∧ P a := by
  cases x using Result.cases with
  | ret a => exact ⟨a,rfl,(spec_ok _).mp h⟩
  | vis => simp at h
  | div => simp at h

private theorem dec (n : Usize) (pos : n > 0#usize) :
    ∃ z : Usize, (n - 1#usize) = ok z ∧ n.val = z.val + 1 := by
  have h : 1 ≤ n.val := by scalar_tac
  obtain ⟨z,e,b⟩ := found (Usize.sub_spec (x := n) (y := 1#usize) h)
  exact ⟨z,e,by change z.val = n.val - 1 ∧ _ at b; omega⟩

/-- Each successful sample is followed by exactly the remaining draws. -/
theorem draw_eq (s : S) (n : Usize) :
    RustIntro.draw r s n = draws r n.val s := by
  rw [RustIntro.draw,RustIntro.draw_loop]
  split
  · rename_i pos
    obtain ⟨z,e,b⟩ := dec n pos
    simp only [e,bind_ok,b,draws]
    apply congrArg (Aeneas.Std.bind (r.sample_one s))
    exact funext fun t => draw_eq t z
  · rw [show n.val = 0 by scalar_tac,draws]
termination_by n.val
decreasing_by omega

/-- A failed batch suppresses that round's draw and every later round. -/
theorem rounds_eq (s : S) (n w : Usize) :
    RustIntro.rounds r s n w = rounds r w n.val s := by
  rw [RustIntro.rounds,RustIntro.rounds_loop]
  split
  · rename_i pos
    obtain ⟨z,e,b⟩ := dec n pos
    simp only [e,bind_ok,b,rounds,thenRead]
    apply congrArg (Aeneas.Std.bind (r.values s w))
    funext result
    rcases result with ⟨(_ | _),t⟩
    · apply congrArg (Aeneas.Std.bind (r.sample_one t))
      exact funext fun u => rounds_eq u z w
    · rfl
  · rw [show n.val = 0 by scalar_tac,rounds]
termination_by n.val
decreasing_by omega

/-- Equality of the actual translated result, including the state at
    rejection, without any assumptions on callback success or purity. -/
theorem run_eq (s : S) (log high groups : Usize)
    (fits : 18 + log.val ≤ Usize.max) :
    RustIntro.run r s log high groups = follow r (plan log.val high.val groups) s := by
  obtain ⟨a,one,ha⟩ := found (Usize.add_spec (x := 1#usize) (y := log) (by scalar_tac))
  obtain ⟨b,extra,hb⟩ := found (Usize.add_spec (x := 18#usize) (y := log) fits)
  change a.val = 1 + log.val at ha
  change b.val = 18 + log.val at hb
  rw [Nat.add_comm] at hb
  simp only [RustIntro.run,one,extra,bind_ok,draw_eq,rounds_eq,ha,hb,plan,follow,thenRead]
  rfl

theorem follow_append (xs ys : List Call) :
    follow r (xs ++ ys) = thenRead (follow r xs) (follow r ys) := by
  induction xs with
  | nil =>
    funext s
    simp only [List.nil_append,thenRead,follow,bind_ok,uncurry_apply_pair]
  | cons a xs ih =>
    funext s
    cases a <;> simp only [List.cons_append,follow,ih,thenRead,Aeneas.Std.bind_assoc]
    all_goals
      apply congrArg (Aeneas.Std.bind _)
      apply funext
      rintro ⟨(_ | _),t⟩ <;> simp only [uncurry_apply_pair,bind_ok]

/-- A failed prefix fixes both the result and final reader state even
    when the failure happened inside a partially consumed batch. -/
theorem run_error (s t : S) (e : E) (log high groups : Usize)
    (fits : 18 + log.val ≤ Usize.max) (xs ys : List Call)
    (parts : plan log.val high.val groups = xs ++ ys)
    (stopped : follow r xs s = ok (.Err e,t)) :
    RustIntro.run r s log high groups = ok (.Err e,t) := by
  rw [run_eq r s log high groups fits,parts,follow_append]
  simp only [thenRead,stopped,bind_ok,uncurry_apply_pair]

/-- An observer for counting a complete run. Its state records samples,
    batch calls and scalar values in that order. -/
def counter : RustIntro.Reader (Nat × Nat × Nat) Empty where
  sample_one s := ok (s.1 + 1, s.2.1, s.2.2)
  values s w := ok (.Ok (),s.1,s.2.1 + 1,s.2.2 + w.val)

private theorem draw_count (n i j k : Nat) :
    draws counter n (i,j,k) = ok (i+n,j,k) := by
  induction n generalizing i with
  | zero => rfl
  | succ n ih =>
    rw [draws,show counter.sample_one (i,j,k) = ok (i+1,j,k) by rfl,bind_ok,ih]
    rw [show i+1+n = i+(n+1) by omega]

private theorem round_count (n i j k : Nat) (w : Usize) :
    rounds counter w n (i,j,k) = ok (.Ok (),i+n,j+n,k+n*w.val) := by
  induction n generalizing i j k with
  | zero => simp only [rounds,Nat.zero_mul,Nat.add_zero]
  | succ n ih =>
    have batch : counter.values (i,j,k) w = ok (.Ok (),i,j+1,k+w.val) := rfl
    have sample : counter.sample_one (i,j+1,k+w.val) = ok (i+1,j+1,k+w.val) := rfl
    simp only [rounds,thenRead,batch,bind_ok,uncurry_apply_pair,sample,ih,Nat.succ_mul]
    congr 1
    simp only [Prod.mk.injEq,true_and]
    omega

theorem complete_counts (log high groups : Usize) (fits : 18 + log.val ≤ Usize.max) :
    RustIntro.run counter (0,0,0) log high groups =
      ok (.Ok (),132 + 4*log.val + high.val,28 + 2*log.val + high.val,
        209 + 5*log.val + 2*high.val + groups.val) := by
  rw [run_eq _ _ _ _ _ fits]
  have batch (i j k : Nat) (w : Usize) :
      counter.values (i,j,k) w = ok (.Ok (),i,j+1,k+w.val) := rfl
  simp only [plan,follow,thenRead,draw_count,round_count,batch,bind_ok,uncurry_apply_pair,
    show (2#usize).val = 2 by rfl,show (3#usize).val = 3 by rfl,
    show (32#usize).val = 32 by rfl,show (64#usize).val = 64 by rfl]
  congr 1
  simp only [Prod.mk.injEq,true_and]
  omega

end Compact.Portable.IntroPlan
