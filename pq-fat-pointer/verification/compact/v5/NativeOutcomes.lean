module
import all TapeBufferReader
public import NativeCaller

/-! Exact ordinary rejection and uniqueness of the complete successful reader tape. -/
@[expose] public section
namespace Compact.Portable.NativeCaller
open Aeneas Aeneas.Std Result WP RustPilot RustWalk
open FlatSpec FlatProtocol FlatContract

abbrev Tape := v5.binding.Tape typed.Read

private theorem tape_eq (x y : Tape) (values : x.values = y.values)
    (tail : x.tail.deref = y.tail.deref) : x = y := by
  have eq : x.tail = y.tail := by
    apply alloc.vec.Vec.ext
    have h := congrArg Slice.val tail
    simpa only [alloc.vec.Vec.deref,Slice.from_val] using h
  cases x
  cases y
  simp_all

/-- An ordinary rejection is exactly a rejection by the independent event reader. -/
theorem read_none_iff (n : Usize) (seed : Root) (p : Slice U8) :
    read n seed p = ok none ↔ readFrom n.val (rootBytes seed) (bytes p) = none := by
  have spec := read_exact n seed p
  constructor
  · intro h
    rw [h,spec_ok] at spec
    exact spec
  · intro h
    obtain ⟨(_ | t),run,rel⟩ := TapeBufferReader.found spec
    · exact run
    · obtain ⟨es,seen,_⟩ := rel
      rw [h] at seen
      contradiction

/-- Every field of a successful tape is determined. The captured event log
    fixes the scalar and opening vectors, and the suffix is the original slice. -/
theorem read_some_iff (n : Usize) (seed : Root) (p : Slice U8) (t : Tape) :
    read n seed p = ok (some t) ↔
      ∃ es, readFrom n.val (rootBytes seed) (bytes p) = some es ∧
        t.tail.deref = p ∧ ReadStore.capture (bytes p) es = some (ReadStore.view t.values) := by
  have spec := read_exact n seed p
  constructor
  · intro h
    rw [h,spec_ok] at spec
    exact spec
  · rintro ⟨es,seen,tail,values⟩
    obtain ⟨(_ | u),run,rel⟩ := TapeBufferReader.found spec
    · simp [Reads,seen] at rel
    · obtain ⟨fs,other,suffix,stored⟩ := rel
      have same : es = fs := Option.some.inj (seen.symm.trans other)
      subst fs
      have eq : u = t := tape_eq _ _
        (ReadStore.unique ReadStore.capture (bytes p) es _ _ stored values) (suffix.trans tail.symm)
      rwa [eq] at run

end Compact.Portable.NativeCaller
