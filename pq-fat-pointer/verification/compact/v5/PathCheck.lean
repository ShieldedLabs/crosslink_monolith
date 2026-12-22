module
public import PathReader

/-! Complete return and error behavior of the translated reader, including
    arbitrary malformed slice lengths and untrusted bitmap words. -/
@[expose] public section
namespace Compact.Portable.PathReader
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatProtocol PathCount

set_option maxHeartbeats 1200000
set_option maxRecDepth 2048

/-- The first failure, in the same order as the original native loop. -/
def reject (n r h c : Nat) : Option RustPaths.Error :=
  if n = 0 ∨ 1024 < n ∨ r ≠ 56*n then some .Roster
  else if h%80 ≠ 0 then some .PartialHint
  else if h < 80*c then some .MissingHint
  else if 80*c = 0 ∨ h ≠ 80*c then some .HintCount
  else none

theorem accepts (n r h c : Nat) :
    reject n r h c = none ↔ 1 ≤ n ∧ n ≤ 1024 ∧ r = 56*n ∧ 0 < c ∧ h = 80*c := by
  unfold reject
  split_ifs <;> simp <;> omega

/-- No sink contract is needed for length and count failures. The final
    continuation is only needed after every guard has passed. -/
theorem dispatch {S : Type} (sink : RustPaths.Sink S) (out : S)
    (n : Usize) (b : Bitmap) (rows hints : Slice U8)
    (P : core.result.Result Unit RustPaths.Error × S → Prop)
    (bad : ∀ e, reject n.val rows.val.length hints.val.length
        (marked b 0 n.val).length = some e → P (.Err e, out))
    (good : reject n.val rows.val.length hints.val.length
        (marked b 0 n.val).length = none →
      RustPaths.read_loop sink out n b rows hints 0#usize 0#usize ⦃ y => P (.Ok (), y) ⦄) :
    RustPaths.read sink out n b rows hints ⦃ P ⦄ := by
  rw [RustPaths.read]
  split
  · have zero : n.val = 0 := by scalar_tac
    simpa only [spec_ok] using (bad .Roster (by simp [reject, zero]))
  have pos : n.val ≠ 0 := by scalar_tac
  split
  · have large : 1024 < n.val := by scalar_tac
    simpa only [spec_ok] using (bad .Roster (by simp [reject, large]))
  have bound : n.val ≤ 1024 := by scalar_tac
  rw [RustPaths.ROW, RustPaths.HINT]
  step as ⟨amount,ha⟩
  split
  · have wrong : rows.val.length ≠ 56*n.val := by scalar_tac
    simpa only [spec_ok] using (bad .Roster (by simp [reject, wrong]))
  have fit : rows.val.length = 56*n.val := by scalar_tac
  step as ⟨rest,hr⟩
  split
  · have spare : hints.val.length%80 ≠ 0 := by scalar_tac
    simpa only [spec_ok] using (bad .PartialHint (by simp [reject, pos, fit, spare, Nat.not_lt.mpr bound]))
  have whole : hints.val.length%80 = 0 := by scalar_tac
  apply spec_bind (count b n bound)
  intro c hc
  have small := length_le b 0 n.val
  step as ⟨required,hq⟩
  split
  · have short : hints.val.length < 80*(marked b 0 n.val).length := by scalar_tac
    simpa only [spec_ok] using (bad .MissingHint (by simp [reject, pos, fit, whole, Nat.not_lt.mpr bound, short]))
  have enough : ¬ hints.val.length < 80*(marked b 0 n.val).length := by scalar_tac
  split
  · have zero : 80*(marked b 0 n.val).length = 0 := by scalar_tac
    simpa only [spec_ok] using (bad .HintCount (by simp [reject, pos, fit, whole, Nat.not_lt.mpr bound, zero]))
  split
  · have extra : hints.val.length ≠ 80*(marked b 0 n.val).length := by scalar_tac
    simpa only [spec_ok] using (bad .HintCount (by simp [reject, pos, fit, whole, Nat.not_lt.mpr bound, enough, extra]))
  apply spec_bind (good ((accepts ..).mpr (by scalar_tac)))
  intro y hy
  simpa only [spec_ok] using hy

/-- In particular, a missing final slot cannot expose any earlier paths. -/
theorem failure {S : Type} (sink : RustPaths.Sink S) (out : S)
    (n : Usize) (b : Bitmap) (rows hints : Slice U8) (e : RustPaths.Error)
    (bad : reject n.val rows.val.length hints.val.length
        (marked b 0 n.val).length = some e) :
    RustPaths.read sink out n b rows hints ⦃ result => result = (.Err e, out) ⦄ := by
  apply dispatch
  · intro e' h
    rw [bad, Option.some.injEq] at h
    rw [h]
  · intro h
    rw [bad] at h
    contradiction

theorem success {S : Type} (sink : RustPaths.Sink S) (view : S → List Path)
    (push : Appends sink view) (out : S) (n : Usize) (b : Bitmap)
    (rows hints : Slice U8)
    (good : reject n.val rows.val.length hints.val.length
        (marked b 0 n.val).length = none) :
    RustPaths.read sink out n b rows hints ⦃ result =>
      result.1 = .Ok () ∧ view result.2 = view out ++
        model (bytes rows) (bytes hints) (marked b 0 n.val) 0 ⦄ := by
  apply dispatch
  · intro e h
    rw [good] at h
    contradiction
  · intro h
    obtain ⟨_, bound, rsize, _, hsize⟩ := (accepts ..).mp h
    apply spec_mono (loop sink view push out n b rows hints 0#usize 0#usize bound
      (by scalar_tac) (by scalar_tac) rsize (by simpa using hsize))
    intro y hy
    exact ⟨rfl, hy⟩

/-- Unconditional total reader with a concrete list sink, on every
    pair of representable input slices. -/
theorem read (out : List Path) (n : Usize) (b : Bitmap) (rows hints : Slice U8) :
    RustPaths.read adapter out n b rows hints ⦃ result =>
      result = match reject n.val rows.val.length hints.val.length
          (marked b 0 n.val).length with
        | some e => (.Err e, out)
        | none => (.Ok (), out ++ model (bytes rows) (bytes hints)
            (marked b 0 n.val) 0) ⦄ := by
  cases h : reject n.val rows.val.length hints.val.length (marked b 0 n.val).length with
  | none =>
    apply spec_mono (success adapter id appends out n b rows hints h)
    intro result hr
    exact Prod.ext hr.1 hr.2
  | some e => exact failure adapter out n b rows hints e h

end Compact.Portable.PathReader
