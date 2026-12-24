module
import all Aeneas.Std.Array.ArraySlice
public import RustRead
public import CompactRoot
public import NamedSolver

/-!
Equality in the extracted native tape compares the extension scalar stream
and every occurrence of every ordered opening. Vector capacities, identity of
a shared sibling allocation and challenge history are not recorded fields.
-/
@[expose] public section
namespace NamedRoster.ReadEquality
open Aeneas Aeneas.Std Result WP RustPilot
open RustRead
open Compact.Portable.Standard (Root rootBytes)
set_option maxHeartbeats 560000

abbrev E := RustRead.field.E
abbrev Path := RustRead.merkle.MerklePath
abbrev Read := RustRead.transcript.Read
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

theorem hashes : Exact (RustRead.Array.Insts.CoreCmpPartialEqArray 32#usize core.cmp.PartialEqU8) := by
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

structure Scalar where
  a : Nat
  b : Nat
  c : Nat
  deriving DecidableEq

structure Opening where
  index : Nat
  leaf : List Nat
  siblings : List (List UInt8)
  deriving DecidableEq

structure Events where
  scalars : List Scalar
  openings : List (List Opening)
  deriving DecidableEq

def scalar (x : E) : Scalar := ⟨x.c0.val, x.c1.val, x.c2.val⟩

def opening (p : Path) : Opening :=
  ⟨p.leaf_index.val, p.leaf.val.map UScalar.val, p.siblings.val.map rootBytes⟩

def events (t : Read) : Events :=
  ⟨t.scalars.val.map scalar, t.openings.val.map (fun o => o.val.map opening)⟩

private theorem scalar_inj : Function.Injective scalar := by
  rintro ⟨a,b,c⟩ ⟨x,y,z⟩ same
  injection same with h₁ h₂ h₃
  change a.val = x.val at h₁
  change b.val = y.val at h₂
  change c.val = z.val at h₃
  rw [UScalar.eq_of_val_eq h₁, UScalar.eq_of_val_eq h₂, UScalar.eq_of_val_eq h₃]

private theorem hash_inj : Function.Injective rootBytes := by
  intro a b same
  rw [Aeneas.Std.Array.eq_iff]
  apply List.map_injective_iff.mpr _ same
  intro x y h
  change UInt8.ofBitVec x.bv = UInt8.ofBitVec y.bv at h
  exact UScalar.eq_of_val_eq (congrArg UInt8.toNat h)

private theorem opening_inj : Function.Injective opening := by
  rintro ⟨i,a,b⟩ ⟨j,c,d⟩ same
  injection same with hi hl hs
  change i.val = j.val at hi
  have index := UScalar.eq_of_val_eq hi
  have leaf : a = c := by
    rw [alloc.vec.Vec.eq_iff]
    exact List.map_injective_iff.mpr (fun _ _ h => UScalar.eq_of_val_eq h) hl
  have siblings : b = d := by
    rw [alloc.vec.Vec.eq_iff]
    exact List.map_injective_iff.mpr hash_inj hs
  subst j c d
  rfl

theorem events_inj : Function.Injective events := by
  rintro ⟨a,b⟩ ⟨c,d⟩ same
  injection same with hs ho
  have scalars : a = c := by
    rw [alloc.vec.Vec.eq_iff]
    exact List.map_injective_iff.mpr scalar_inj hs
  have openings : b = d := by
    rw [alloc.vec.Vec.eq_iff]
    apply List.map_injective_iff.mpr _ ho
    intro x y same
    rw [alloc.vec.Vec.eq_iff]
    exact List.map_injective_iff.mpr opening_inj same
  subst c d
  rfl

theorem compare (a b : Read) :
    RustRead.compare a b ⦃ out => out = decide (events a = events b) ⦄ := by
  unfold RustRead.compare
  apply spec_mono (records a b)
  intro flag eq
  apply Bool.eq_iff_iff.mpr
  rw [eq, decide_eq_true_eq]
  exact ⟨congrArg events, fun h => events_inj h⟩

def nativeOps (walk : Usize → Root → Slice U8 → Result (Option Read))
    (solve : RustInstance.Instance → Slice U8 → Result (Option Read)) : Solver.Operations Read where
  walk := walk
  solve := solve
  compare := transcript.Read.Insts.CoreCmpPartialEqRead

def spec (walk : Nat → Bytes → Bytes → Option Events)
    (solve : Solver.Input → Bytes → Option Events) : Solver.Specification Events where
  walk := walk
  solve := solve
  equal a b := decide (a = b)

/-- The remaining two obligations are the executions that produce an
    observation from each pass. The native comparator is already discharged. -/
def proofBody (walk : Usize → Root → Slice U8 → Result (Option Read))
    (solve : RustInstance.Instance → Slice U8 → Result (Option Read))
    (first : Nat → Bytes → Bytes → Option Events)
    (second : Solver.Input → Bytes → Option Events)
    (walk_checked : ∀ n seed tail,
      walk n seed tail ⦃ out => out.map events = first n.val (rootBytes seed) (bytes tail) ⦄)
    (solve_checked : ∀ ctx tail,
      solve ctx tail ⦃ out => out.map events = second (Solver.input ctx) (bytes tail) ⦄) :
    Solver.ProofBody (nativeOps walk solve) (spec first second) where
  values := events
  walk := walk_checked
  solve := solve_checked
  compare := compare

end NamedRoster.ReadEquality
