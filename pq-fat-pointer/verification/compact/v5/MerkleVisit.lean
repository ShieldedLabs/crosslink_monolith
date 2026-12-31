module
import all Init.Control.State
import all Init.Control.Option
public import MerkleHistory

/-! The streaming reader really produces the history needed for
    per-occurrence path reconstruction. -/
@[expose] public section
namespace Compact.Portable.MerkleFrontier
open FlatSpec PhysicalTape

set_option maxHeartbeats 1500000

abbrev Trace := List Node × List (List Node)

variable {M : Type → Type} [Monad M]

/-- Save the expanded ordered level before advancing, as in Transcript.merkle. -/
def visit (read : M Bytes) (hash : Bytes → Bytes) : Nat → List Node → M Trace
  | 0, xs => pure (xs, [])
  | d+1, xs => do
    let pairs ← (scan xs).mapM (fill read)
    let (top,levels) ← visit read hash d (pairs.map (compress hash))
    pure (top,pairs.flatMap entries :: levels)

variable [LawfulMonad M]

theorem paired_continue {A : Type} (read : M Bytes) (requests : List Request)
    (f g : List Branch → M A)
    (same : ∀ pairs, List.Forall₂ Fills requests pairs → f pairs = g pairs) :
    (requests.mapM (fill read) >>= f) = (requests.mapM (fill read) >>= g) := by
  induction requests generalizing f g with
  | nil => simpa using same [] .nil
  | cons req rest ih =>
    rw [List.mapM_cons]
    cases h : req.peer with
    | none =>
      simp only [fill, h, bind_assoc, pure_bind]
      apply congrArg (Bind.bind read)
      funext value
      apply ih
      intro pairs ok
      apply same
      exact .cons ⟨value,Or.inl h,rfl⟩ ok
    | some value =>
      simp only [fill, h, bind_assoc, pure_bind]
      apply ih
      intro pairs ok
      apply same
      exact .cons ⟨value,Or.inr h,rfl⟩ ok

/-- Every successful continuation is reached with an actual shared
    traversal. A short read cannot fabricate a later completed level. -/
theorem visit_continue {A : Type} (read : M Bytes) (hash : Bytes → Bytes)
    (d : Nat) (xs : List Node) (f g : Trace → M A)
    (same : ∀ result, History hash d xs result.1 result.2 → f result = g result) :
    (visit read hash d xs >>= f) = (visit read hash d xs >>= g) := by
  induction d generalizing xs f g with
  | zero => simpa [visit] using same (xs,[]) (.root xs)
  | succ d ih =>
    rw [visit]
    simp only [bind_assoc, pure_bind]
    apply paired_continue
    intro pairs ok
    apply ih
    rintro ⟨top,levels⟩ higher
    exact same _ (.step ok higher)

def traverse (d : Nat) (xs : List Node) : Program Trace :=
  visit (PhysicalChecks.back PhysicalChecks.sibling) parentHash d xs

theorem projection (root : Bytes) (d : Nat) (xs : List Node) :
    (do let (top,_) ← traverse d xs
        pure (top.all (fun x => x.2 == root))) = checkedRoot root d xs := by
  induction d generalizing xs with
  | zero => simp [traverse,visit,checkedRoot]
  | succ d ih =>
    unfold traverse at *
    rw [visit,checkedRoot]
    simp only [layer,stream,bind_assoc,pure_bind]
    apply congrArg (Bind.bind _)
    funext pairs
    exact ih _

/-- The storage-aware checked reader and the independent root traversal
    return the same result and consume precisely the same siblings. -/
theorem projection_exact (root : Bytes) (d : Nat) (xs : List Node) (h : Frontier d xs) :
    (do let (top,_) ← traverse d xs
        pure (top.all (fun x => x.2 == root))) = (do
      let top ← climbed 0 d xs
      pure (top == [(0,root)])) := by
  rw [projection, climb_eq root 0 d xs h]

/-- All projection and position hypotheses hold on the actual success
    branch of the streaming traversal. -/
theorem accepted_continue {A : Type} (root : Bytes) (d : Nat) (xs : List Node)
    (valid : Frontier d xs) (f g : List (List Node) → Program A)
    (same : ∀ levels, History parentHash d xs [(0,root)] levels → f levels = g levels) :
    (do let (top,levels) ← traverse d xs
        guard (top.all (fun x => x.2 == root))
        f levels) = (do
      let (top,levels) ← traverse d xs
      guard (top.all (fun x => x.2 == root))
      g levels) := by
  apply visit_continue
  rintro ⟨top,levels⟩ h
  have eq := root_guard (history_top h valid) root
  dsimp only at h eq ⊢
  by_cases ok : top == [(0,root)]
  · have one : top = [(0,root)] := by simpa using ok
    subst top
    rw [same _ h]
  · have bad : (top.all (fun x => x.2 == root)) = false := by
      rw [eq]
      simpa using ok
    simp [guard, bad]

end Compact.Portable.MerkleFrontier
