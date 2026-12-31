module
import all Init.Control.State
public import TapeCursor
public import PilotBridge

/-!
Little-endian scalar and nonce acquisition from the native unread window.
A partial failure retains the unread suffix after the last complete word.
The reference cursor discards the whole state on failure.
-/
@[expose] public section
namespace Compact.Portable.TapeScalar
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatProtocol

set_option maxHeartbeats 900000

def wordModel (p : Bytes) : Option (Nat × Bytes) :=
  if 8 ≤ p.length then some (low 8 p, p.drop 8) else none

def wordBytes (r : U64 × Slice U8) := (r.1.val, bytes r.2)

theorem word (p : Slice U8) :
    RustRoster.tape_word p ⦃ out => out.map wordBytes = wordModel (bytes p) ⦄ := by
  unfold RustRoster.tape_word
  apply spec_bind (TapeCursor.front p 8#usize)
  intro o ho
  change o.map TapeCursor.pairBytes = TapeCursor.cutFront (bytes p) 8 at ho
  unfold TapeCursor.cutFront at ho
  cases o with
  | none =>
    split at ho
    · simp at ho
    · rename_i hn
      rw [wordModel, ite_eq_right hn]
      simp [spec_ok]
  | some pair =>
    obtain ⟨chunk,rest⟩ := pair
    split at ho
    · rename_i fits
      simp only [Option.map_some, TapeCursor.pairBytes, Option.some.injEq, Prod.mk.injEq] at ho
      obtain ⟨front, back⟩ := ho
      have size : chunk.val.length = 8 := by
        rw [← bytes_length, front, List.length_take, Nat.min_eq_left fits]
      dsimp only
      apply spec_bind (u32_at_spec _ _ (by scalar_tac))
      intro lo hlo
      have h0 := u32_lt (bytes chunk) 0
      change lo.val = Pilot.u32 (bytes chunk) 0 at hlo
      apply spec_bind (UScalar.cast_inBounds_spec _ _ (by scalar_tac))
      intro a ha
      apply spec_bind (u32_at_spec _ _ (by scalar_tac))
      intro hi hhi
      have h4 := u32_lt (bytes chunk) 4
      change hi.val = Pilot.u32 (bytes chunk) 4 at hhi
      apply spec_bind (UScalar.cast_inBounds_spec _ _ (by scalar_tac))
      intro b hb
      step as ⟨m,hm⟩
      step as ⟨v,hv⟩
      have value : v.val = Pilot.u64 (bytes chunk) 0 := by
        simp [Pilot.u64, hv, ha, hm, hb, hlo, hhi]
      rw [← PilotBridge.read_eight] at value
      rw [wordModel, ite_eq_left fits]
      simp [wordBytes, value, RosterSpec.read, low, front, back, List.take_take]
    · simp at ho

abbrev Limbs := Nat × Nat × Nat

def model (p : Bytes) : Option Limbs × Bytes :=
  match wordModel p with
  | none => (none, p)
  | some (a,q) =>
    match wordModel q with
    | none => (none, q)
    | some (b,s) =>
      match wordModel s with
      | none => (none, s)
      | some (c,t) => (some (a,b,c), t)

def decode (r : Option (U64 × U64 × U64) × Slice U8) : Option Limbs × Bytes :=
  (r.1.map (fun x => (x.1.val, x.2.1.val, x.2.2.val)), bytes r.2)

theorem scalar (p : Slice U8) :
    RustRoster.tape_scalar p ⦃ out => decode out = model (bytes p) ⦄ := by
  unfold RustRoster.tape_scalar model
  apply spec_bind (word p)
  intro o h
  rw [← h]
  rcases o with _ | ⟨a,q⟩
  · simp [spec_ok, decode]
  dsimp only [Option.map_some, wordBytes]
  apply spec_bind (word q)
  intro o h
  rw [← h]
  rcases o with _ | ⟨b,s⟩
  · simp [spec_ok, decode]
  dsimp only [Option.map_some, wordBytes]
  apply spec_bind (word s)
  intro o h
  rw [← h]
  rcases o with _ | ⟨c,t⟩ <;> simp [spec_ok, decode, wordBytes]

def limbs (p : Bytes) : Limbs :=
  (low 8 p, low 8 (p.drop 8), low 8 (p.drop 16))

def pack (x : Limbs) : Nat :=
  x.1 + 2^64 * x.2.1 + 2^128 * x.2.2

def shortUsed (n : Nat) : Nat := if 16 ≤ n then 16 else if 8 ≤ n then 8 else 0

theorem complete (p : Bytes) (h : 24 ≤ p.length) :
    model p = (some (limbs p), p.drop 24) := by
  have a : 8 ≤ p.length := by omega
  have b : 8 ≤ p.length-8 := by omega
  have c : 8 ≤ p.length-16 := by omega
  simp [model, wordModel, a, b, c, limbs, List.drop_drop]

theorem partial_read (p : Bytes) (h : p.length < 24) :
    model p = (none, p.drop (shortUsed p.length)) := by
  by_cases a : 8 ≤ p.length
  · by_cases b : 16 ≤ p.length
    · have hb : 8 ≤ p.length-8 := by omega
      have hc : ¬8 ≤ p.length-16 := by omega
      simp [model, wordModel, a, hb, hc, List.drop_drop, shortUsed, b]
    · have hb : ¬8 ≤ p.length-8 := by omega
      simp [model, wordModel, a, hb, shortUsed, b]
  · have b : ¬16 ≤ p.length := by omega
    simp [model, wordModel, a, b, shortUsed]

private theorem low_split (p : Bytes) (a b : Nat) :
    low (a+b) p = low a p + 256^a * low b (p.drop a) := by
  induction a generalizing p with
  | zero => simp [low, RosterSpec.le]
  | succ a ih =>
    cases p with
    | nil => simp [low, RosterSpec.le]
    | cons h t =>
      rw [Nat.succ_add]
      change h.toNat + 256 * low (a+b) t =
        h.toNat + 256 * low a t + 256^(a+1) * low b (t.drop a)
      rw [ih, pow_succ', Nat.mul_add, Nat.add_assoc, Nat.mul_assoc]

theorem packed (p : Bytes) : pack (limbs p) = low 24 p := by
  rw [show 24 = 8+16 by rfl, low_split, show 16 = 8+8 by rfl, low_split (p.drop 8),
    List.drop_drop]
  unfold pack limbs
  simp only [show 8+8 = 16 by rfl, show 256^8 = 2^64 by rfl]
  omega

/-- This concerns nonce width only. No claim about the grinding predicate
    or about which proofs reach a checked nonce read. -/
theorem nonce_width (p : Bytes) :
    ((limbs p).2.1 = 0 ∧ (limbs p).2.2 = 0) ↔ low 24 p < 2^64 := by
  have small : (limbs p).1 < 2^64 := by
    change RosterSpec.read p 0 8 < 2^64
    rw [PilotBridge.read_eight, Pilot.u64]
    have := u32_lt p 0
    have := u32_lt p (0+4)
    omega
  rw [← packed, pack]
  omega

theorem exact_read (p : Slice U8) :
    RustRoster.tape_scalar p ⦃ out =>
      let r := decode out
      if 24 ≤ (bytes p).length then
        r = (some (limbs (bytes p)), (bytes p).drop 24) ∧
        pack (limbs (bytes p)) = low 24 (bytes p)
      else
        r = (none, (bytes p).drop (shortUsed (bytes p).length)) ⦄ := by
  apply spec_mono (scalar p)
  intro x hx
  dsimp only
  rw [hx]
  split
  · exact ⟨complete _ (by assumption), packed _⟩
  · exact partial_read _ (by omega)

/-- A whole scalar fits ahead of the back cursor. The reference reader
    records precisely the extracted value and leaves the same unread bytes.
    Establishing this front budget at each native call is separate. -/
theorem read_scalar (p : Slice U8) (c : Cursor)
    (window : bytes p = c.front ++ c.back.reverse) (budget : 24 ≤ c.front.length) :
    RustRoster.tape_scalar p ⦃ out =>
      ∃ (x : Limbs) (d : Cursor), decode out = (some x, d.front ++ d.back.reverse) ∧
        readScalar.run c = some ((), d) ∧ d.events = .value (pack x) :: c.events ∧
        d.sponge = absorb c.sponge ((bytes p).take 24) ∧
        (x.2.1 = 0 ∧ x.2.2 = 0 ↔ low 24 (bytes p) < 2^64) ⦄ := by
  apply spec_mono (scalar p)
  intro out h
  have fits : 24 ≤ (bytes p).length := by rw [window, List.length_append]; omega
  let d := {c with
    front := c.front.drop 24
    sponge := absorb c.sponge (c.front.take 24)
    events := .value (low 24 (c.front.take 24)) :: c.events}
  refine ⟨limbs (bytes p), d, ?_, ?_, ?_, ?_, nonce_width _⟩
  · rw [h, complete _ fits, window, List.drop_append_of_le_length budget]
  · simp [readScalar, takeFront, guard, budget, d]
  · rw [packed, window]
    simp [d, low, List.take_append_of_le_length budget, List.take_take]
  · rw [window, List.take_append_of_le_length budget]

end Compact.Portable.TapeScalar
