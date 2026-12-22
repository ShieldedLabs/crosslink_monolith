module
public import RustLevel
public import ReaderGeometry

/-!
One round of the v5 reader. The extracted helper only checks its arithmetic
domain. Its actual inputs come from an index in the rate-one query table.
The indexed theorem assumes that lookup and proves every field including the
padded Merkle width. It does not verify the lookup implementation or transcript.
-/
@[expose] public section
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP

abbrev RustLevel.Schedule := Usize × Usize × Usize × Usize × Usize × Bool

namespace Compact.Portable.ReaderLevel
open FlatProtocol
set_option maxHeartbeats 1000000

/-- The query count is passed through by the caller. The helper returns the
    five other level fields and the padded width in machine words. -/
def unpack (count : Nat) (v : RustLevel.Schedule) : Level × Nat :=
  let (f,r,d,w,p,last) := v
  (⟨f.val, r.val, d.val, count, w.val, last⟩, p.val)

def admissible (mu lanes index length count : Nat) : Prop :=
  18 ≤ mu ∧ mu ≤ 30 ∧ 1 ≤ lanes ∧ lanes ≤ 64 ∧ length ≤ 6 ∧
  index < length ∧ 1 ≤ count ∧ count ≤ 226 ∧ 6 + 4 * index ≤ mu

instance (mu lanes index length count : Nat) :
    Decidable (admissible mu lanes index length count) := by
  unfold admissible
  infer_instance

def expected (mu lanes index length count : Nat) : Option (Level × Nat) :=
  if admissible mu lanes index length count then
    let r := mu - (6 + 4 * index)
    some (⟨if index = 0 then 6 else 4, r, r + (1 + 3 * index), count,
           if index = 0 then lanes else 48, index + 1 == length⟩,
          if index = 0 then 64 else 48)
  else none

/-- For arbitrary machine words the Rust arithmetic terminates without
    overflow, underflow or panic. Out-of-domain words yield ordinary None. -/
theorem schedule_exact (mu lanes index length count : Usize) :
    RustLevel.schedule mu lanes index length count ⦃ out =>
      out.map (unpack count.val) = expected mu.val lanes.val index.val length.val count.val ⦄ := by
  unfold RustLevel.schedule
  iterate 8
    split
    · have bad : ¬ admissible mu.val lanes.val index.val length.val count.val := by
        unfold admissible
        scalar_tac
      simp [expected, bad]
  have ib : index.val < 6 := by scalar_tac
  step as ⟨off,ho⟩
  step as ⟨used,hu⟩
  split
  · have bad : ¬ admissible mu.val lanes.val index.val length.val count.val := by
      unfold admissible
      scalar_tac
    simp [expected,bad]
  have ok : admissible mu.val lanes.val index.val length.val count.val := by
    unfold admissible
    scalar_tac
  rw [expected,ite_eq_left ok]
  step as ⟨rem,hr⟩
  step as ⟨one,h1⟩
  step as ⟨triple,h3⟩
  step as ⟨depth,hd⟩
  step as ⟨next,hn⟩
  have hrem : rem.val = mu.val - (6 + 4 * index.val) := by scalar_tac
  have hdep : depth.val = rem.val + (1 + 3 * index.val) := by scalar_tac
  have last : decide (next = length) = (index.val + 1 == length.val) := by
    rw [Bool.eq_iff_iff,decide_eq_true_eq,beq_iff_eq]
    constructor <;> intro <;> scalar_tac
  split
  · have hi : index.val = 0 := by scalar_tac
    rw [spec_ok,Option.map_some]
    simp [unpack,hdep,hrem,last,hi]
  · have hi : index.val ≠ 0 := by scalar_tac
    rw [spec_ok,Option.map_some]
    simp [unpack,hdep,hrem,last,hi]

/-- This finite check is over the independent Lean query table only. -/
theorem query_bounds (mu : Nat) (range : 18 ≤ mu ∧ mu ≤ 30) :
    (queries mu).length + 1 = mu / 4 ∧
      ∀ count ∈ queries mu, 1 ≤ count ∧ count ≤ 226 := by
  have all : ∀ m : Fin 31, 18 ≤ m.val →
      (queries m.val).length + 1 = m.val / 4 ∧
        ∀ c ∈ queries m.val, 1 ≤ c ∧ c ≤ 226 := by decide +kernel
  exact all ⟨mu, by omega⟩ range.1

/-- Exact agreement at any occupied index, including the final-round flag,
    actual words, and the separate padded Merkle width. -/
theorem schedule_indexed (mu lanes index length count : Usize) (g : Shape)
    (hm : mu.val = g.mu) (hw : lanes.val = g.lanes)
    (range : 18 ≤ g.mu ∧ g.mu ≤ 30) (width : 1 ≤ g.lanes ∧ g.lanes ≤ 64)
    (hl : length.val = (queries g.mu).length)
    (hq : (queries g.mu)[index.val]? = some count.val) :
    RustLevel.schedule mu lanes index length count ⦃ out =>
      ∃ v, (levels g)[index.val]? = some v ∧
        out.map (unpack count.val) = some (v, if index.val = 0 then 64 else 48) ⦄ := by
  obtain ⟨hlen,hc⟩ := query_bounds g.mu range
  have bounds := hc count.val (List.mem_of_getElem? hq)
  obtain ⟨hi, _⟩ := List.getElem?_eq_some_iff.mp hq
  have valid : admissible mu.val lanes.val index.val length.val count.val := by
    unfold admissible
    omega
  apply spec_mono (schedule_exact mu lanes index length count)
  intro out h
  rw [h,expected,ite_eq_left valid,hm,hw,hl]
  simp only [levels,List.getElem?_map,List.getElem?_zipIdx,hq,Option.map_some,Nat.zero_add]
  exact ⟨_,rfl,rfl⟩

/-- Every supported signer count supplies the required width and variable
    range. The arithmetic is discharged independently of machine operations. -/
theorem signer_bounds (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024) :
    (18 ≤ (shape k).mu ∧ (shape k).mu ≤ 30) ∧
    (1 ≤ (shape k).lanes ∧ (shape k).lanes ≤ 64) := by
  obtain ⟨_,bcap,gmin,_,hcap,wcap⟩ := ReaderGeometry.bounds k lo hi
  have bmin : 10 ≤ (shape k).blockLog := Nat.le_max_left _ _
  have hmin : 2 ≤ (shape k).highLog := by
    change 2 ≤ (3 * (shape k).groups - 1).log2 + 1
    have nz : 3 * (shape k).groups - 1 ≠ 0 := by omega
    have lower := (Nat.le_log2 (k := 1) nz).mpr (by omega)
    omega
  refine ⟨?_,?_,wcap⟩
  · change 18 ≤ (shape k).blockLog + 6 + (shape k).highLog ∧
      (shape k).blockLog + 6 + (shape k).highLog ≤ 30
    omega
  · change 1 ≤ 3 * (shape k).groups * 2^(6 - (shape k).highLog)
    exact Nat.mul_pos (by omega) (Nat.two_pow_pos _)

theorem schedule_signer (mu lanes index length count : Usize)
    (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024)
    (hm : mu.val = (shape k).mu) (hw : lanes.val = (shape k).lanes)
    (hl : length.val = (queries (shape k).mu).length)
    (hq : (queries (shape k).mu)[index.val]? = some count.val) :
    RustLevel.schedule mu lanes index length count ⦃ out =>
      ∃ v, (levels (shape k))[index.val]? = some v ∧
        out.map (unpack count.val) = some (v, if index.val = 0 then 64 else 48) ⦄ := by
  obtain ⟨range,width⟩ := signer_bounds k lo hi
  exact schedule_indexed mu lanes index length count (shape k) hm hw range width hl hq

/-- The caller receives a nonzero query depth, a valid word width, and at
    most five residual variables in the final round. In particular, the
    machine shift for the final scalar count is exact. -/
theorem level_bounds (g : Shape) (index : Nat) (v : Level)
    (range : 18 ≤ g.mu ∧ g.mu ≤ 30) (width : 1 ≤ g.lanes ∧ g.lanes ≤ 64)
    (level : (levels g)[index]? = some v) :
    1 ≤ v.depth ∧ v.depth ≤ 25 ∧ 1 ≤ v.words ∧
    v.words ≤ (if index = 0 then 64 else 48) ∧
    1 ≤ v.count ∧ v.count ≤ 226 ∧
    (v.final = true → v.remaining ≤ 5 ∧
      ∀ e : Usize, e.val = v.remaining → (1#usize <<< e) ⦃ y => y.val = 2^v.remaining ⦄) := by
  obtain ⟨hlen,hc⟩ := query_bounds g.mu range
  simp only [levels,List.getElem?_map,List.getElem?_zipIdx] at level
  cases hq : (queries g.mu)[index]? with
  | none => simp [hq] at level
  | some c =>
    obtain ⟨hi,_⟩ := List.getElem?_eq_some_iff.mp hq
    have bounds := hc c (List.mem_of_getElem? hq)
    simp only [hq,Option.map_some,Nat.zero_add,Option.some.injEq] at level
    subst v
    refine ⟨?_,?_,?_,?_,bounds.1,bounds.2,?_⟩
    · simp only
      omega
    · simp only
      omega
    · simp only
      split <;> omega
    · simp only
      split <;> omega
    · simp only [beq_iff_eq]
      intro last
      refine ⟨by omega,?_⟩
      intro e he
      rw [← he]
      exact ReaderGeometry.shift e (by omega)

end Compact.Portable.ReaderLevel
