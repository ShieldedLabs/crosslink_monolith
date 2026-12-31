module
import all Init.Control.State
public import CompactKernels

/-!
Correspondence for individual transport primitives and completed sequences
of byte reads. The trace includes every consumed token, even when several
challenge positions use the same Merkle row. It does not assert that the
native walk generates the required trace, or that any check on its contents
passes.
-/

@[expose] public section
namespace Compact.Portable.TapeCursor
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatProtocol

def cutFront (p : Bytes) (n : Nat) : Option (Bytes × Bytes) :=
  if n ≤ p.length then some (p.take n, p.drop n) else none

def cutBack (p : Bytes) (n : Nat) : Option (Bytes × Bytes) :=
  if n ≤ p.length then some (p.drop (p.length - n), p.take (p.length - n)) else none

def pairBytes (p : Slice U8 × Slice U8) := (bytes p.1, bytes p.2)

/-- The translated primitive either returns the requested bytes and remainder
    or returns none without a failure, including for n = Usize.max. -/
theorem front (p : Slice U8) (n : Usize) :
    RustRoster.tape_front p n ⦃ out => out.map pairBytes = cutFront (bytes p) n.val ⦄ := by
  unfold RustRoster.tape_front
  try dsimp only
  split
  · have bad : ¬ n.val ≤ p.val.length := by scalar_tac
    simp [spec_ok, cutFront, bad]
  · have fits : n.val ≤ p.val.length := by scalar_tac
    step as ⟨a, b, _, _, left, right⟩
    simp [cutFront, pairBytes, fits, bytes, left, right, List.map_take, List.map_drop]

theorem back (p : Slice U8) (n : Usize) :
    RustRoster.tape_back p n ⦃ out => out.map pairBytes = cutBack (bytes p) n.val ⦄ := by
  unfold RustRoster.tape_back
  try dsimp only
  split
  · have bad : ¬ n.val ≤ p.val.length := by scalar_tac
    simp [spec_ok, cutBack, bad]
  · have fits : n.val ≤ p.val.length := by scalar_tac
    step as ⟨atByte, h⟩
    have delta : atByte.val = p.val.length - n.val := by scalar_tac
    step as ⟨a, b, _, _, left, right⟩
    simp [cutBack, pairBytes, fits, bytes, left, right, delta,
      List.map_take, List.map_drop]

theorem cut_front_iff (p x y : Bytes) :
    cutFront p x.length = some (x,y) ↔ p = x ++ y := by
  constructor
  · intro h
    unfold cutFront at h
    split at h
    · have e := congrArg (fun z : Bytes × Bytes => z.1 ++ z.2) (Option.some.inj h)
      simpa only [List.take_append_drop] using e
    · contradiction
  · rintro rfl
    rw [cutFront, ite_eq_left (by rw [List.length_append]; omega), List.take_left, List.drop_left]

theorem cut_back_iff (p x y : Bytes) :
    cutBack p x.length = some (x,y) ↔ p = y ++ x := by
  constructor
  · intro h
    unfold cutBack at h
    split at h
    · have e := congrArg (fun z : Bytes × Bytes => z.2 ++ z.1) (Option.some.inj h)
      simpa only [List.take_append_drop] using e
    · contradiction
  · rintro rfl
    rw [cutBack, ite_eq_left (by rw [List.length_append]; omega), List.length_append,
      Nat.add_sub_cancel, List.drop_left, List.take_left]

inductive Token where
  | front (value : Bytes)
  | back (value : Bytes)

def frontStream : List Token → Bytes
  | [] => []
  | .front x :: ts => x ++ frontStream ts
  | .back _ :: ts => frontStream ts

/-- The Lean cursor stores the back of the proof in reversed byte order. -/
def backStream : List Token → Bytes
  | [] => []
  | .front _ :: ts => backStream ts
  | .back x :: ts => x.reverse ++ backStream ts

/-- The native transport keeps all unread bytes in a single window. -/
def Completed : List Token → Bytes → Prop
  | [], p => p = []
  | .front x :: ts, p => ∃ rest, cutFront p x.length = some (x,rest) ∧ Completed ts rest
  | .back x :: ts, p => ∃ rest, cutBack p x.length = some (x,rest) ∧ Completed ts rest

theorem completed_iff (ts : List Token) (p : Bytes) :
    Completed ts p ↔ p = frontStream ts ++ (backStream ts).reverse := by
  induction ts generalizing p with
  | nil => simp [Completed, frontStream, backStream]
  | cons t ts ih =>
    cases t <;> simp [Completed, frontStream, backStream, cut_front_iff, cut_back_iff,
      ih, List.append_assoc]

/-- A native scalar reads three 8-byte words. Two applications combine
    those into the single 24-byte scalar used by FlatProtocol. -/
theorem adjacent_front (x y : Bytes) (ts : List Token) (p : Bytes) :
    Completed (.front x :: .front y :: ts) p ↔ Completed (.front (x ++ y) :: ts) p := by
  simp [completed_iff, frontStream, backStream, List.append_assoc]

/-- These are the actual Lean transport operations, isolated from the sponge. -/
def Replayed : List Token → Cursor → Prop
  | [], c => c.front = [] ∧ c.back = []
  | .front x :: ts, c =>
    ∃ d, (takeFront x.length).run c = some (x,d) ∧ Replayed ts d
  | .back x :: ts, c =>
    ∃ d, (takeBack x.length).run c = some (x,d) ∧ Replayed ts d

private theorem failure_run (c : Cursor) : (failure : Walk Unit).run c = none := rfl

private theorem recover_front (x : Bytes) (c d : Cursor)
    (h : (takeFront x.length).run c = some (x,d)) :
    c.front = x ++ d.front ∧ c.back = d.back := by
  have pair : c.front.take x.length = x ∧ {c with front := c.front.drop x.length} = d := by
    by_cases full : x.length ≤ c.front.length
    · simpa [takeFront, guard, full] using h
    · simp [takeFront, guard, full, failure_run] at h
  obtain ⟨word, rfl⟩ := pair
  have eq := List.take_append_drop x.length c.front
  rw [word] at eq
  exact ⟨eq.symm, rfl⟩

private theorem recover_back (x : Bytes) (c d : Cursor)
    (h : (takeBack x.length).run c = some (x,d)) :
    c.front = d.front ∧ c.back = x.reverse ++ d.back := by
  have pair : (c.back.take x.length).reverse = x ∧ {c with back := c.back.drop x.length} = d := by
    by_cases full : x.length ≤ c.back.length
    · simpa [takeBack, guard, full] using h
    · simp [takeBack, guard, full, failure_run] at h
  obtain ⟨word, rfl⟩ := pair
  have rev : c.back.take x.length = x.reverse := by simpa using congrArg List.reverse word
  have eq := List.take_append_drop x.length c.back
  rw [rev] at eq
  exact ⟨rfl, eq.symm⟩

theorem replayed_iff (ts : List Token) (c : Cursor) :
    Replayed ts c ↔ c.front = frontStream ts ∧ c.back = backStream ts := by
  induction ts generalizing c with
  | nil => rfl
  | cons t ts ih =>
    cases t with
    | front x =>
      constructor
      · rintro ⟨d, h, more⟩
        obtain ⟨f,b⟩ := recover_front x c d h
        obtain ⟨left,right⟩ := (ih d).mp more
        rw [frontStream, backStream, f, b, left, right]
        exact ⟨rfl,rfl⟩
      · rintro ⟨f,b⟩
        change c.front = x ++ frontStream ts at f
        let d := {c with front := frontStream ts}
        have ec : c = {d with front := x ++ d.front} := by
          change c = {c with front := x ++ frontStream ts}
          rw [← f]
        refine ⟨d, ?_, (ih d).mpr ⟨rfl,b⟩⟩
        exact (congrArg (fun u => (takeFront x.length).run u) ec).trans (read_front_token d x)
    | back x =>
      constructor
      · rintro ⟨d, h, more⟩
        obtain ⟨f,b⟩ := recover_back x c d h
        obtain ⟨left,right⟩ := (ih d).mp more
        rw [frontStream, backStream, f, b, left, right]
        exact ⟨rfl,rfl⟩
      · rintro ⟨f,b⟩
        change c.back = x.reverse ++ backStream ts at b
        let d := {c with back := backStream ts}
        have ec : c = {d with back := x.reverse ++ d.back} := by
          change c = {c with back := x.reverse ++ backStream ts}
          rw [← b]
        refine ⟨d, ?_, (ih d).mpr ⟨f,rfl⟩⟩
        exact (congrArg (fun u => (takeBack x.length).run u) ec).trans (read_back_token d x)

/-- Complete transport agrees even on malformed inputs for any fixed trace
    whose requested front bytes match the schedule. This concerns complete
    consumption. On truncated packets, the one-window implementation may
    fail at a later individual read. -/
theorem framing (ts : List Token) (p seed : Bytes) (k : Nat)
    (budget : (frontStream ts).length = frontBytes (shape k)) :
    Completed ts p ↔ Replayed ts {
      front := p.take (frontBytes (shape k))
      back := (p.drop (frontBytes (shape k))).reverse
      sponge := ⟨seed, []⟩ } := by
  rw [completed_iff, replayed_iff, ← budget]
  change p = frontStream ts ++ (backStream ts).reverse ↔
    p.take (frontStream ts).length = frontStream ts ∧
      (p.drop (frontStream ts).length).reverse = backStream ts
  constructor
  · rintro rfl
    simp
  · rintro ⟨left,right⟩
    have suffix : p.drop (frontStream ts).length = (backStream ts).reverse := by
      simpa only [List.reverse_reverse] using congrArg List.reverse right
    have eq := List.take_append_drop (frontStream ts).length p
    rw [left, suffix] at eq
    exact eq.symm

/-- Connect the extracted machine step to a completed reference trace.
    The continuation accounts for the rest of the raw window. -/
theorem next_front (p : Slice U8) (n : Usize) (x seed : Bytes) (k : Nat) (ts : List Token)
    (width : n.val = x.length)
    (budget : (frontStream (.front x :: ts)).length = frontBytes (shape k)) :
    RustRoster.tape_front p n ⦃ out =>
      (∃ rest, out.map pairBytes = some (x,rest) ∧ Completed ts rest) ↔
      Replayed (.front x :: ts) {
        front := (bytes p).take (frontBytes (shape k))
        back := ((bytes p).drop (frontBytes (shape k))).reverse
        sponge := ⟨seed, []⟩ } ⦄ := by
  apply spec_mono (front p n)
  intro out h
  rw [h, width, ← framing _ (bytes p) seed k budget, Completed]

theorem next_back (p : Slice U8) (n : Usize) (x seed : Bytes) (k : Nat) (ts : List Token)
    (width : n.val = x.length)
    (budget : (frontStream (.back x :: ts)).length = frontBytes (shape k)) :
    RustRoster.tape_back p n ⦃ out =>
      (∃ rest, out.map pairBytes = some (x,rest) ∧ Completed ts rest) ↔
      Replayed (.back x :: ts) {
        front := (bytes p).take (frontBytes (shape k))
        back := ((bytes p).drop (frontBytes (shape k))).reverse
        sponge := ⟨seed, []⟩ } ⦄ := by
  apply spec_mono (back p n)
  intro out h
  rw [h, width, ← framing _ (bytes p) seed k budget, Completed]

end Compact.Portable.TapeCursor
