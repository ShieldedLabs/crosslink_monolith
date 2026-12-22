module
public import Aeneas

/-!
A diagnostic compiler simplification for the extracted reader. Equality
covers every slice and every machine width, including out-of-bounds errors.
Only construction of the length-indexed output lists changes.
-/
@[expose] public section
namespace Compact.LinearSlice
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Data.ListN
universe u

/-- Keep each partial length next to the already constructed suffix. -/
def pack {α : Type u} (xs : List α) : Σ n, ListN α n :=
  xs.foldr (fun x p => ⟨p.1 + 1,.cons x p.2⟩) ⟨0,.nil⟩

theorem pack_exact {α : Type u} (xs : List α) :
    pack xs = ⟨xs.length,ListN.fromList xs⟩ := by
  induction xs with
  | nil => rfl
  | cons x xs ih =>
    rw [show pack (x :: xs) = ⟨(pack xs).1 + 1,.cons x (pack xs).2⟩ from rfl,ih]
    rfl

def rebuild {α : Type u} (xs : List α) (h : xs.length ≤ Usize.max) : Slice α :=
  let p := pack xs
  ⟨p.1,p.2,(congrArg Sigma.fst (pack_exact xs)).trans_le h⟩

theorem rebuild_exact {α : Type u} (xs : List α) (h : xs.length ≤ Usize.max) :
    rebuild xs h = Slice.from xs h := by
  apply Slice.ext
  exact congrArg (fun p : Σ n, ListN α n => p.2.toList) (pack_exact xs)

def splitAt {α : Type u} (s : Slice α) (n : Usize) : Result (Slice α × Slice α) :=
  if h : n ≤ s.length then
    let x := (s.val.splitAt n.val).fst
    let y := (s.val.splitAt n.val).snd
    ok (rebuild x (by scalar_tac),rebuild y (by scalar_tac))
  else fail .panic

@[csimp] theorem split_exact : @core.slice.Slice.split_at.{u} = @splitAt.{u} := by
  funext α s n
  unfold core.slice.Slice.split_at splitAt
  split
  · simp only [rebuild_exact]
  · rfl

end Compact.LinearSlice
