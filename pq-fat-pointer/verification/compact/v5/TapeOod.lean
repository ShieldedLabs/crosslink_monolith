module
import all Init.Control.State
public import TapeDigest
public import CompactAgreement

/-!
The native v5 reader opens a commitment, draws one challenge for each
remaining variable, then reads a single out-of-domain evaluation. The
extracted controller is used at the start and in every nonfinal WHIR round.
Its concrete Lean adapter below calls both extracted byte decoders and
the independent sponge. No reader law or assumed transcript trace is used.
-/

@[expose] public section
namespace Compact.Portable.TapeOod
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatProtocol

set_option maxHeartbeats 1200000

/-- The literal opening fragment in the independent schedule. -/
def opening (n : Nat) : Walk Bytes := do
  let d ← readRoot
  draw n
  readScalars 1
  return d

/-- Control-flow extraction is independent of the following verifier checks. -/
private theorem factor (n : Nat) (rest : Bytes → Walk Unit) :
    ∃ k : Bytes → Walk Unit, (do
      let d ← readRoot
      draw n
      readScalars 1
      rest d) = (opening n >>= k) := by
  exact ⟨rest, by simp only [opening, bind_assoc, pure_bind]⟩

theorem schedule_starts (g : Shape) :
    ∃ rest : Bytes → Walk Unit, schedule g = (opening g.mu >>= rest) := by
  unfold schedule
  exact factor g.mu _

/-- The three operations use the reference sponge, recording one digest
    event for both observations, one event per draw and one scalar event. -/
def rootState (c : Cursor) : Cursor :=
  let d := c.front.take 32
  {c with
    front := c.front.drop 32
    sponge := absorb (absorb c.sponge (TapeDigest.padded (d.take 16)))
      (TapeDigest.padded (d.drop 16))
    events := .digest d :: c.events}

def advance (c : Cursor) : Cursor :=
  let (x,s) := match c.ground with
    | some v => (v, c.sponge)
    | none => let (v, _, next) := squeeze c.sponge; (v,next)
  {c with sponge := s, ground := none, events := .challenge x :: c.events}

def draws : Nat → Cursor → Cursor
  | 0, c => c
  | n+1, c => draws n (advance c)

def valueState (c : Cursor) : Cursor :=
  let a := c.front.take 24
  {c with
    front := c.front.drop 24
    sponge := absorb c.sponge a
    events := .value (low 24 a) :: c.events}

theorem draws_shape (n : Nat) (c : Cursor) :
    (draws n c).front = c.front ∧ (draws n c).back = c.back ∧
    (draws n c).events.length = c.events.length + n := by
  induction n generalizing c with
  | zero => simp [draws]
  | succ n ih =>
    obtain ⟨hf,hb,he⟩ := ih (advance c)
    rw [draws, hf, hb, he]
    simp [advance, Nat.add_comm, Nat.add_left_comm]

private def drawList (i n : Nat) : Walk Unit := do
  for _ in List.range' i n do discard challenge

private theorem drawList_run (i n : Nat) (c : Cursor) :
    (drawList i n).run c = some ((), draws n c) := by
  induction n generalizing i c with
  | zero => rfl
  | succ n ih =>
    unfold drawList
    simp only [List.range'_succ, List.forIn_cons, bind_assoc, pure_bind]
    exact ih (i+1) (advance c)

theorem draw_run (n : Nat) (c : Cursor) :
    (draw n).run c = some ((), draws n c) := by
  have h := drawList_run 0 n c
  unfold draw drawList at *
  simpa only [_root_.Std.Legacy.Range.forIn_eq_forIn_range', _root_.Std.Legacy.Range.size,
    Nat.sub_zero, Nat.add_sub_cancel, Nat.div_one] using h

private theorem root_run (c : Cursor) (h : 32 ≤ c.front.length) :
    readRoot.run c = some (c.front.take 32, rootState c) := by
  simp [readRoot, takeFront, guard, h, rootState, TapeDigest.padded]

private theorem one_scalar (c : Cursor) :
    (readScalars 1).run c = readScalar.run c := by
  simp [readScalars, _root_.Std.Legacy.Range.size]

private theorem value_run (c : Cursor) (h : 24 ≤ c.front.length) :
    (readScalars 1).run c = some ((), valueState c) := by
  rw [one_scalar]
  simp [readScalar, takeFront, guard, h, valueState]

private theorem failure_run (c : Cursor) : (failure : Walk Unit).run c = none := rfl

theorem opening_run (n : Nat) (c : Cursor) :
    (opening n).run c =
      if 56 ≤ c.front.length then
        some (c.front.take 32, valueState (draws n (rootState c)))
      else none := by
  by_cases first : 32 ≤ c.front.length
  · have size : (draws n (rootState c)).front.length = c.front.length - 32 := by
      rw [(draws_shape ..).1]
      simp [rootState]
    by_cases full : 56 ≤ c.front.length
    · have last : 24 ≤ (draws n (rootState c)).front.length := by omega
      simp [opening, root_run c first, draw_run, value_run _ last, full]
    · have last : ¬ 24 ≤ (draws n (rootState c)).front.length := by omega
      have fail : (readScalars 1).run (draws n (rootState c)) = none := by
        rw [one_scalar]
        simp [readScalar, takeFront, guard, last, failure_run]
      simp [opening, root_run c first, draw_run, fail, full]
  · have full : ¬ 56 ≤ c.front.length := by omega
    have fail : readRoot.run c = none := by simp [readRoot, takeFront, guard, first, failure_run]
    simp [opening, fail, full]

/-- The concrete callback state contains no precomputed event stream.
    There is just one unread slice. An opening may start only when
    there is no cached grinding challenge, as required by native observe.
    A fresh transcript satisfies this by construction. -/
structure Reader where
  tail : Slice U8
  sponge : Sponge
  events : List Event

def Reader.view (r : Reader) : Cursor :=
  ⟨bytes r.tail, [], r.sponge, r.events, none⟩

abbrev Reply (α : Type) := core.result.Result α Unit × Reader

def root (r : Reader) : Result (Reply TapeDigest.Digest) := do
  let out ← RustRoster.tape_root r.tail
  match out with
  | none => ok (.Err (), r)
  | some (digest, (a,b), tail) =>
    let lo := TapeDigest.slot (TapeDigest.triple a)
    let hi := TapeDigest.slot (TapeDigest.triple b)
    ok (.Ok digest, {r with
      tail := tail
      sponge := absorb (absorb r.sponge lo) hi
      events := .digest (bytes digest.to_slice) :: r.events})

def sample (r : Reader) : Reader :=
  let next := advance r.view
  {r with sponge := next.sponge, events := next.events}

def value (r : Reader) : Result (Reply Unit) := do
  let (out, tail) ← RustRoster.tape_scalar r.tail
  match out with
  | none => ok (.Err (), {r with tail := tail})
  | some words =>
    let x := TapeDigest.triple words
    ok (.Ok (), {r with
      tail := tail
      sponge := absorb r.sponge (TapeDigest.slot x)
      events := .value (TapeScalar.pack x) :: r.events})

def adapter : RustRoster.OodReader Reader Unit where
  root := root
  draw s := ok (sample s)
  value := value

/-- No synthetically supplied message bytes. The projections below
    observe only what the translated root and scalar readers return. -/
def answer (result : Reply TapeDigest.Digest) : Option Bytes × Cursor :=
  (match result.1 with
    | .Ok d => some (bytes d.to_slice)
    | .Err _ => none, result.2.view)

def outcome (result : Reply TapeDigest.Digest) : Option (Bytes × Cursor) :=
  (answer result).1.map fun d => (d, (answer result).2)

def frontier (n : Nat) (c : Cursor) : Option Bytes × Cursor :=
  if 32 ≤ c.front.length then
    let mid := draws n (rootState c)
    if 24 ≤ mid.front.length then
      (some (c.front.take 32), valueState mid)
    else
      (none, {mid with front := mid.front.drop (TapeScalar.shortUsed mid.front.length)})
  else (none,c)

private theorem encode_word (p : Bytes) (size : 8 ≤ p.length) :
    littleEndian 8 (low 8 p) = p.take 8 := by
  have h : (p.take 8).length = 8 := by rw [List.length_take, Nat.min_eq_left size]
  apply (RosterSpec.le_injective ((littleEndian_length ..).trans h.symm)).mp
  apply littleEndian_read
  simpa only [low, h] using RosterSpec.le_lt (p.take 8)

theorem scalar_bytes (p : Bytes) (size : 24 ≤ p.length) :
    TapeDigest.slot (TapeScalar.limbs p) = p.take 24 := by
  simp only [TapeDigest.slot, TapeScalar.limbs, encode_word p (by omega),
    encode_word (p.drop 8) (by rw [List.length_drop]; omega),
    encode_word (p.drop 16) (by rw [List.length_drop]; omega)]
  rw [show 24 = 16+8 by rfl, List.take_add, show 16 = 8+8 by rfl, List.take_add]

private theorem root_full (s : Reader) (fits : 32 ≤ s.view.front.length) :
    root s ⦃ out => ∃ d r, out = (.Ok d, r) ∧
      bytes d.to_slice = s.view.front.take 32 ∧ r.view = rootState s.view ⦄ := by
  unfold root
  apply spec_bind (TapeDigest.root s.tail)
  intro out h
  change 32 ≤ (bytes s.tail).length at fits
  rw [TapeDigest.rootModel, TapeCursor.cutFront, ite_eq_left fits] at h
  rcases out with _ | ⟨d, ⟨a,b⟩, tail⟩
  · contradiction
  simp only [TapeDigest.rootBytes, Option.map_some, Option.some.injEq, Prod.mk.injEq] at h
  change bytes d.to_slice = (bytes s.tail).take 32 ∧
      (TapeDigest.triple a, TapeDigest.triple b) = TapeDigest.halves ((bytes s.tail).take 32) ∧
      bytes tail = (bytes s.tail).drop 32 at h
  have hd := h.1
  have ha := congrArg Prod.fst h.2.1
  have hb := congrArg Prod.snd h.2.1
  dsimp only at ha hb
  have ht := h.2.2
  have slots := TapeDigest.ordered_slots ((bytes s.tail).take 32)
    (by rw [List.length_take, Nat.min_eq_left fits])
  simp [spec_ok, Reader.view, rootState, hd, ht, ha, hb, slots.1, slots.2]

private theorem root_short (s : Reader) (short : s.view.front.length < 32) :
    root s ⦃ out => out = (.Err (), s) ⦄ := by
  unfold root
  apply spec_bind (TapeDigest.short s.tail short).1
  rintro _ rfl
  simp [spec_ok]

private theorem value_full (s : Reader) (fits : 24 ≤ s.view.front.length) :
    value s ⦃ out => out.1 = .Ok () ∧ out.2.view = valueState s.view ⦄ := by
  unfold value
  apply spec_bind (TapeScalar.scalar s.tail)
  rintro ⟨o,rest⟩ h
  change 24 ≤ (bytes s.tail).length at fits
  rw [TapeScalar.complete _ fits] at h
  rcases o with _ | x
  · simp [TapeScalar.decode] at h
  simp only [TapeScalar.decode, Option.map_some, Prod.mk.injEq, Option.some.injEq] at h
  change TapeDigest.triple x = TapeScalar.limbs (bytes s.tail) ∧ bytes rest = _ at h
  simp [spec_ok, Reader.view, valueState, h.1, h.2, scalar_bytes _ fits, TapeScalar.packed,
    low, List.take_take]

private theorem value_short (s : Reader) (short : s.view.front.length < 24) :
    value s ⦃ out => out.1 = .Err () ∧
      out.2.view = {s.view with front := s.view.front.drop (TapeScalar.shortUsed s.view.front.length)} ⦄ := by
  unfold value
  apply spec_bind (TapeScalar.scalar s.tail)
  rintro ⟨o,rest⟩ h
  change (bytes s.tail).length < 24 at short
  rw [TapeScalar.partial_read _ short] at h
  cases o with
  | some => simp [TapeScalar.decode] at h
  | none =>
    simp only [TapeScalar.decode, Option.map_none, Prod.mk.injEq] at h
    simp [spec_ok, Reader.view, h.2]

/-- This describes both failure exits, not just complete messages. -/
theorem consumed (n : Nat) (c : Cursor) :
    (frontier n c).2.front =
      c.front.drop (if c.front.length < 32 then 0 else
        32 + min 3 ((c.front.length-32)/8) * 8) := by
  unfold frontier
  simp only [valueState, (draws_shape ..).1, rootState, List.length_drop, List.drop_drop]
  unfold TapeScalar.shortUsed
  split_ifs <;> dsimp only <;> first | rfl | omega | (apply congrArg (fun i => c.front.drop i); omega)

theorem complete_iff (n : Nat) (c : Cursor) :
    (frontier n c).1.isSome = true ↔ 56 ≤ c.front.length := by
  unfold frontier
  simp only [(draws_shape ..).1, rootState, List.length_drop]
  split_ifs <;> simp <;> omega

def joined (c : Cursor) : Cursor :=
  {c with front := c.front ++ c.back.reverse, back := []}

theorem joined_draws (n : Nat) (c : Cursor) :
    draws n (joined c) = joined (draws n c) := by
  induction n generalizing c with
  | zero => rfl
  | succ n ih =>
    rw [draws, draws]
    exact ih (advance c)

theorem joined_root (c : Cursor) (fits : 32 ≤ c.front.length) :
    rootState (joined c) = joined (rootState c) := by
  simp [joined, rootState, List.take_append_of_le_length fits,
    List.drop_append_of_le_length fits]

theorem joined_value (c : Cursor) (fits : 24 ≤ c.front.length) :
    valueState (joined c) = joined (valueState c) := by
  simp [joined, valueState, List.take_append_of_le_length fits,
    List.drop_append_of_le_length fits]

/-- When there is a separate back region the whole opening must fit at
    the front. With no back region this includes every truncation. -/
theorem correspondence (n : Nat) (c : Cursor)
    (budget : 56 ≤ c.front.length ∨ c.back = []) :
    (frontier n (joined c)).1.map (fun d => (d, (frontier n (joined c)).2)) =
      ((opening n).run c).map (fun r => (r.1, joined r.2)) := by
  rw [opening_run]
  by_cases fits : 56 ≤ c.front.length
  · have first : 32 ≤ c.front.length := by omega
    have first' : 32 ≤ (joined c).front.length := by
      simp only [joined, List.length_append]; omega
    have last : 24 ≤ (draws n (rootState c)).front.length := by
      rw [(draws_shape ..).1]
      simp only [rootState, List.length_drop]
      omega
    have last' : 24 ≤ (joined (draws n (rootState c))).front.length := by
      simp only [joined, List.length_append]; omega
    simp only [frontier, ite_eq_left first', joined_root _ first, joined_draws,
      ite_eq_left last', joined_value _ last, ite_eq_left fits, Option.map_some]
    rw [show (joined c).front.take 32 = c.front.take 32 by
      exact List.take_append_of_le_length first]
  · have size : (joined c).front.length = c.front.length := by
      simp [joined, budget.resolve_left fits]
    have bad : (frontier n (joined c)).1 = none := by
      cases h : (frontier n (joined c)).1
      · rfl
      · exact False.elim (fits (size ▸ (complete_iff n (joined c)).mp (by rw [h]; rfl)))
    rw [bad, ite_eq_right fits]
    rfl

def initial (g : Shape) (seed tail : Bytes) : Cursor :=
  {front := tail.take (frontBytes g), back := (tail.drop (frontBytes g)).reverse
   sponge := ⟨seed, []⟩}

theorem initial_budget (g : Shape) (seed tail : Bytes) :
    56 ≤ (initial g seed tail).front.length ∨ (initial g seed tail).back = [] := by
  have size : 56 ≤ frontBytes g := by simp only [frontBytes]; omega
  by_cases fits : 56 ≤ tail.length
  · left
    rw [show (initial g seed tail).front = tail.take (frontBytes g) by rfl, List.length_take]
    omega
  · right
    simp [initial, List.drop_eq_nil_of_le (by omega : tail.length ≤ frontBytes g)]

/-- Every requested challenge is drawn once, and the translated counter
    decrement terminates without underflow for arbitrary machine words. -/
theorem draw_loop (s : Reader) (n : Usize) :
    RustRoster.read_ood_loop adapter s n ⦃ t => t.view = draws n.val s.view ⦄ := by
  rw [RustRoster.read_ood_loop]
  split
  · have pos : 0 < n.val := by scalar_tac
    simp only [adapter]
    step as ⟨m, hm⟩
    apply spec_mono (draw_loop (sample s) m)
    intro t ht
    rw [show n.val = m.val + 1 by omega, draws, ht]
    rfl
  · have zero : n.val = 0 := by scalar_tac
    rw [spec_ok, zero, draws]
termination_by n.val
decreasing_by scalar_decr_tac

/-- Totality, both short-read exits, exact root, unread suffix, event
    accumulator, cached challenge, and sponge of the extracted controller. -/
theorem exact_read (s : Reader) (n : Usize) :
    RustRoster.read_ood adapter s n ⦃ out => answer out = frontier n.val s.view ⦄ := by
  unfold RustRoster.read_ood
  by_cases first : 32 ≤ s.view.front.length
  · apply spec_bind (root_full s first)
    rintro _ ⟨d, r, rfl, hd, hr⟩
    simp only [frontier, ite_eq_left first]
    apply spec_bind (draw_loop r n)
    intro t ht
    rw [hr] at ht
    rw [← ht]
    by_cases last : 24 ≤ t.view.front.length
    · apply spec_bind (value_full t last)
      rintro ⟨err, z⟩ ⟨he, hz⟩
      change err = _ at he
      subst err
      simp [spec_ok, answer, hd, hz, last]
    · apply spec_bind (value_short t (by omega))
      rintro ⟨err, z⟩ ⟨he, hz⟩
      change err = _ at he
      subst err
      simp [spec_ok, answer, hz, last]
  · apply spec_bind (root_short s (by omega))
    rintro _ rfl
    simp [spec_ok, answer, frontier, first]

/-- Recover the independent pair of cursors after a successful 56-byte
    read, without guessing where the authentication paths begin. -/
def separate (remaining : Nat) (r : Cursor) : Cursor :=
  {r with front := r.front.take remaining, back := (r.front.drop remaining).reverse}

private theorem separate_joined (c : Cursor) :
    separate c.front.length (joined c) = c := by
  simp [separate, joined]

/-- The native state is one unread window. The reference has an explicit
    front budget. At an interior call the caller supplies this invariant
    and the absence of a pending grind via equality of the cursor views. -/
theorem resume (s : Reader) (n : Usize) (c : Cursor)
    (window : s.view = joined c) (budget : 56 ≤ c.front.length ∨ c.back = []) :
    RustRoster.read_ood adapter s n ⦃ out =>
      (outcome out).map (fun r => (r.1, separate (c.front.length-56) r.2)) =
        (opening n.val).run c ⦄ := by
  apply spec_mono (exact_read s n)
  intro out h
  unfold outcome
  rw [h, window, correspondence _ _ budget, opening_run]
  split
  · have left : (valueState (draws n.val (rootState c))).front.length = c.front.length - 56 := by
      simp only [valueState, (draws_shape ..).1, rootState, List.length_drop]
      omega
    rw [← left, Option.map_some, Option.map_some, separate_joined]
  · rfl

def fresh (seed : Bytes) (p : Slice U8) : Reader := ⟨p, ⟨seed, []⟩, []⟩

theorem fresh_window (g : Shape) (seed : Bytes) (p : Slice U8) :
    (fresh seed p).view = joined (initial g seed (bytes p)) := by
  simp [fresh, Reader.view, initial, joined]

theorem initial_read (g : Shape) (bound : g.mu ≤ 30) (seed : Bytes) (p : Slice U8) :
    let c := initial g seed (bytes p)
    RustRoster.read_ood adapter (fresh seed p) (machine g.mu (by unfold fitsWord; scalar_tac)) ⦃ out =>
      (outcome out).map (fun r => (r.1, separate (c.front.length-56) r.2)) =
        (opening g.mu).run c ∧
      bytes out.2.tail = (bytes p).drop (if (bytes p).length < 32 then 0 else
        32 + min 3 (((bytes p).length-32)/8) * 8) ∧
      ((answer out).1.isSome = true ↔ 56 ≤ (bytes p).length) ⦄ := by
  let s := fresh seed p
  let n := machine g.mu (by unfold fitsWord; scalar_tac)
  let c := initial g seed (bytes p)
  apply spec_and (resume s n c (fresh_window g seed p) (initial_budget g seed (bytes p)))
  apply spec_mono (exact_read s n)
  intro out h
  constructor
  · exact (congrArg (fun x => x.2.front) h).trans (consumed _ _)
  · rw [h]; exact complete_iff _ _

/-- Feed the returned digest and recovered pair of cursors to the rest
    of the independent schedule. A failure suppresses the continuation. -/
def continueWith (c : Cursor) (rest : Bytes → Walk Unit) (out : Reply TapeDigest.Digest) :
    Option (Unit × Cursor) :=
  ((outcome out).map (fun r => (r.1, separate (c.front.length-56) r.2))).bind
    (fun r => (rest r.1).run r.2)

/-- A single continuation per shape works for all seeds and slices.
    Only the initial opening is replaced by the extracted implementation.
    All subsequent verifier checks still use the independent model. -/
theorem schedule_prefix (g : Shape) (bound : g.mu ≤ 30) :
    ∃ rest : Bytes → Walk Unit, schedule g = (opening g.mu >>= rest) ∧
      ∀ (seed : Bytes) (p : Slice U8),
        let c := initial g seed (bytes p)
        RustRoster.read_ood adapter (fresh seed p)
          (machine g.mu (by unfold fitsWord; scalar_tac)) ⦃ out =>
            continueWith c rest out = (schedule g).run c ⦄ := by
  obtain ⟨rest,h⟩ := schedule_starts g
  refine ⟨rest,h,?_⟩
  intro seed p
  apply spec_mono (initial_read g bound seed p)
  intro out hread
  unfold continueWith
  rw [hread.1, h]
  rfl

/-- Every supported signer count meets the replay shape guards. These
    are the independent natural-number calculations, not native shifts. -/
theorem shape_bounds (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024) :
    18 ≤ (shape k).mu ∧ (shape k).mu ≤ 30 ∧ (shape k).lanes ≤ 64 := by
  let b := max 10 (max 10 ((561*k-1).log2+1) - 4)
  let g := (561*k + 2^b - 1)/2^b
  let h := (3*g - 1).log2 + 1
  have nz : 561*k-1 ≠ 0 := by omega
  have logcap : (561*k-1).log2 < 20 := (Nat.log2_lt nz).mpr (by omega)
  have big : (561*k-1).log2 < b + 4 := by unfold b; omega
  have cover := (Nat.log2_lt nz).mp big
  rw [pow_add] at cover
  have pos : 0 < 2^b := Nat.two_pow_pos b
  have gpos : 1 ≤ g := (Nat.le_div_iff_mul_le pos).mpr (by omega)
  have cap : g < 17 := (Nat.div_lt_iff_lt_mul pos).mpr (by omega)
  have nz' : 3*g-1 ≠ 0 := by omega
  have min := (Nat.le_log2 (k := 1) nz').mpr (by omega)
  have max := (Nat.log2_lt (k := 6) nz').mpr (by omega)
  have hcap : h ≤ 6 := by unfold h; omega
  have span : 3*g ≤ 2^h := by
    have p := (Nat.log2_lt nz').mp (show (3*g-1).log2 < h by unfold h; omega)
    omega
  change 18 ≤ b+6+h ∧ b+6+h ≤ 30 ∧ 3*g * 2^(6-h) ≤ 64
  refine ⟨by unfold b h; omega, by unfold b; omega, ?_⟩
  apply Nat.le_trans (Nat.mul_le_mul_right _ span)
  rw [← pow_add, Nat.add_sub_of_le hcap]
  decide

def finish (run : Option (Unit × Cursor)) : Option (List Event) := do
  let (_,s) ← run
  guard (s.front.isEmpty && s.back.isEmpty && s.ground.isNone)
  return s.events.reverse

/-- Substituting the extracted prefix into the independent replay returns
    exactly the same event list or rejection, on every proof suffix.
    The remainder is the same Lean continuation for all inputs of a shape. -/
theorem replay_prefix (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024) :
    ∃ rest : Bytes → Walk Unit, schedule (shape k) = (opening (shape k).mu >>= rest) ∧
      ∀ (seed : Bytes) (p : Slice U8),
        RustRoster.read_ood adapter (fresh seed p)
          (machine (shape k).mu (by
            have := (shape_bounds k lo hi).2.1
            unfold fitsWord
            scalar_tac)) ⦃ out =>
            finish (continueWith (initial (shape k) seed (bytes p)) rest out) =
              replay k seed (bytes p) ⦄ := by
  obtain ⟨low,high,lanes⟩ := shape_bounds k lo hi
  obtain ⟨rest,eq,law⟩ := schedule_prefix (shape k) high
  refine ⟨rest,eq,?_⟩
  intro seed p
  apply spec_mono (law seed p)
  intro out h
  rw [h]
  simp [replay, guard, lo, hi, low, high, lanes, finish, initial]

end Compact.Portable.TapeOod
