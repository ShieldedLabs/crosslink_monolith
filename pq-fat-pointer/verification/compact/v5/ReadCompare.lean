module
import all Aeneas.Std.Array.ArraySlice
public import ReaderNonceWindow
public import MerklePath
public import ReplayBinding

/-!
Equality in the extracted native tape compares the extension scalar stream
and every occurrence of every ordered opening. Vector capacities, identity of
a shared sibling allocation and challenge history are not recorded fields.
-/
@[expose] public section
namespace Compact.Portable.ReadStore
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol RustNonce
set_option maxHeartbeats 560000

abbrev E := RustNonce.field.E
abbrev Path := RustNonce.merkle.MerklePath
abbrev Read := RustNonce.transcript.Read
abbrev Vec := alloc.vec.Vec

def Exact {A : Type} (inst : core.cmp.PartialEq A A) : Prop :=
  ∀ x y, inst.eq x y ⦃ b => b = true ↔ x = y ⦄

theorem vectors {A : Type} (inst : core.cmp.PartialEq A A) (h : Exact inst) :
    Exact (core.cmp.PartialEqVec inst) := by
  intro x y
  simp only [alloc.vec.partial_eq.PartialEqVec.eq]
  split
  next same =>
    apply spec_mono (core.slice.cmp.allM_pairs_eq_spec inst.eq h x.val y.val same)
    intro b hb
    rw [alloc.vec.Vec.eq_iff]
    exact hb
  next ne =>
    have hd : x ≠ y := fun eq => ne (by rw [eq])
    simp [spec_ok, hd]

theorem limbs : Exact field.K.Insts.CoreCmpPartialEqK := by
  intro x y
  simp [field.K.Insts.CoreCmpPartialEqK.eq, spec_ok]

theorem scalars : Exact field.E.Insts.CoreCmpPartialEqE := by
  rintro ⟨x₀,x₁,x₂⟩ ⟨y₀,y₁,y₂⟩
  simp only [field.E.Insts.CoreCmpPartialEqE.eq]
  split_ifs <;> simp_all [spec_ok]

theorem hashes : Exact (RustNonce.Array.Insts.CoreCmpPartialEqArray 32#usize core.cmp.PartialEqU8) := by
  intro x y
  simp only [core.array.equality.PartialEqArray.eq]
  simp only [Array.length, x.property, y.property, ↓reduceIte]
  apply spec_mono (core.slice.cmp.allM_pairs_eq_spec
    (fun (x y : U8) => do let b ← core.cmp.PartialEqU8.ne x y; ok (¬ b))
    (by
      intro a b
      simp [spec_ok]
      constructor
      · exact UScalar.eq_of_val_eq
      · rintro rfl; rfl)
    x.val y.val (by simp))
  intro b hb
  rw [Array.eq_iff]
  exact hb


theorem paths : Exact merkle.MerklePath.Insts.CoreCmpPartialEqMerklePath := by
  rintro ⟨i,leaf,siblings⟩ ⟨j,leaf',siblings'⟩
  simp only [merkle.MerklePath.Insts.CoreCmpPartialEqMerklePath.eq]
  split
  next eq =>
    subst j
    apply spec_bind (vectors _ limbs leaf leaf')
    rintro (_ | _) matched
    · have h : leaf ≠ leaf' := mt matched.mpr (by decide)
      simp [h,spec_ok]
    · have h : leaf = leaf' := matched.mp rfl
      subst leaf'
      apply spec_mono (vectors _ hashes siblings siblings')
      intro b hb
      simpa using hb
  next ne => simp [spec_ok,ne]

theorem records : Exact transcript.Read.Insts.CoreCmpPartialEqRead := by
  rintro ⟨s,o⟩ ⟨t,p⟩
  simp only [transcript.Read.Insts.CoreCmpPartialEqRead.eq]
  apply spec_bind (vectors _ scalars s t)
  rintro (_ | _) matched
  · have h : s ≠ t := mt matched.mpr (by decide)
    simp [h,spec_ok]
  · have h : s = t := matched.mp rfl
    subst t
    apply spec_mono (vectors _ (vectors _ paths) o p)
    intro b hb
    simpa using hb

end Compact.Portable.ReadStore
