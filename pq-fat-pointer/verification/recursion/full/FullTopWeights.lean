module
public import FullTensor

/-!
The lazy selector used by the parent prover in `full/proof.rs`.
The point and gate index are the same as for the dense equality table.
The later reverse sweep is modeled separately in FullTensor.
-/
@[expose] public section
namespace Compact.TopWeights
open FatPointer.Wiring Compact.Tensor

variable {F : Type} [CommSemiring F]

/-- The low index masks off all but d bits. If the high table contains
one entry, its only possible value is one and no high lookup is needed. -/
def lookup (p : List F) (d i : ℕ) : Option F := do
  let low := serial (p.take d)
  let high := serial (p.drop d)
  let w ← low[i &&& (low.length - 1)]?
  if high.length = 1 then return w
  let h ← high[i >>> d]?
  return w * h

theorem lookup_eq (p : List F) {d i : ℕ} (hd : d ≤ p.length) (hi : i < 2 ^ p.length) :
    lookup p d i = some (eqWeight p i) := by
  have lane : i % 2 ^ d < 2 ^ (p.take d).length := by
    rw [List.length_take_of_le hd]
    exact Nat.mod_lt i (Nat.two_pow_pos d)
  have block : i / 2 ^ d < 2 ^ (p.drop d).length := by
    rw [List.length_drop]
    exact (coordinates hd (Nat.le_refl _) hi).1
  simp only [lookup, serial_length, List.length_take_of_le hd, List.length_drop,
    Nat.and_two_pow_sub_one_eq_mod, Nat.shiftRight_eq_div_pow]
  rw [serial_entry _ lane, serial_entry _ block]
  by_cases h : d = p.length
  · subst d
    simp [Nat.mod_eq_of_lt hi]
  · rw [split_eq p hd]
    simp [show p.length - d ≠ 0 by omega, mul_comm]

/-- The actual split uses at most nine bits and never assumes 512 gates. -/
theorem dense_eq (p : List F) {i : ℕ} (hi : i < 2 ^ p.length) :
    lookup p (min p.length 9) i = (serial p)[i]? := by
  rw [lookup_eq p (Nat.min_le_left _ _) hi, serial_entry p hi]

inductive Row (F : Type)
  | pad
  | equality (z : F)
  | bit (v : Bool)
  | data (x y z : F)

/-- Only a successful checked equality may be represented by a zero row.
An ordinary row can be an arbitrary base or extension triple. -/
def Valid : Row F → Prop
  | .equality z => 0 * 0 = z
  | _ => True

abbrev Triple (F : Type) := F × F × F

def raw : Row F → Triple F
  | .pad => (0, 0, 0)
  | .equality z => (0, 0, z)
  | .bit v => if v then (1, 1, 1) else (0, 0, 0)
  | .data x y z => (x, y, z)

def denseRow (w : F) (r : Row F) : Triple F :=
  let (x, y, z) := raw r
  (w * x, y, w * z)

def projected (p : List F) (i : ℕ) : Row F → Option (Triple F)
  | .pad | .equality _ => some (0, 0, 0)
  | .bit v => do
    let w ← lookup p (min p.length 9) i
    return if v then (w, 1, w) else (0, 0, 0)
  | .data x y z => do
    let w ← lookup p (min p.length 9) i
    return (x * w, y, z * w)

theorem row_eq (p : List F) {i : ℕ} (hi : i < 2 ^ p.length) (r : Row F) (h : Valid r) :
    projected p i r = some (denseRow (eqWeight p i) r) := by
  have e := lookup_eq p (Nat.min_le_left p.length 9) hi
  cases r with
  | pad => simp [projected, denseRow, raw]
  | equality z =>
    have zero : z = 0 := by simpa [Valid] using h.symm
    simp [projected, denseRow, raw, zero]
  | bit v => cases v <;> simp [projected, denseRow, raw, e]
  | data x y z => simp [projected, denseRow, raw, e, mul_comm]

/-- Every visited row in order for any prefix within capacity, including
a clipped final block or an explicitly zero-padded tail. -/
theorem rows_eq (p : List F) {n : ℕ} (cap : n ≤ 2 ^ p.length)
    (rows : ℕ → Row F) (ok : ∀ i, i < n → Valid (rows i)) :
    (List.range n).map (fun i => projected p i (rows i)) =
      (List.range n).map (fun i => some (denseRow (eqWeight p i) (rows i))) := by
  apply List.map_congr_left
  intro i hi
  have live := List.mem_range.mp hi
  exact row_eq p (lt_of_lt_of_le live cap) _ (ok i live)

/-- The nonconstant path visits the full table for at most 4096 gates.
Larger inputs are rounded up to the next multiple of 256. -/
def visits (gates log : ℕ) :=
  if gates ≤ 4096 then 2 ^ log else ((gates + 255) / 256) * 256

theorem visits_fit {gates log : ℕ} (cap : gates ≤ 2 ^ log) :
    gates ≤ visits gates log ∧ visits gates log ≤ 2 ^ log := by
  unfold visits
  split
  · exact ⟨cap, le_rfl⟩
  · have large : 8 ≤ log := by
      by_contra h
      have : (2 : ℕ) ^ log ≤ 2 ^ 8 := Nat.pow_le_pow_right (by decide) (by omega)
      omega
    have factor : 2 ^ log = 256 * 2 ^ (log - 8) := by
      calc
        (2 : ℕ) ^ log = 2 ^ (8 + (log - 8)) := by rw [Nat.add_sub_of_le large]
        _ = _ := by rw [pow_add]; rfl
    rw [factor] at cap ⊢
    omega

end Compact.TopWeights
