module
import all Init.Control.State
import all Init.Control.Option
public import NativeJourney

/-! Relate the single-slice observations directly to the independent
    FlatProtocol.openRows. The indexed reference may skip duplicate
    parents, while the native traversal consumes both siblings at once. -/
@[expose] public section
namespace Compact.Portable.ReaderOpening
open FlatSpec FlatProtocol MerkleFrontier
set_option maxHeartbeats 1500000
set_option maxRecDepth 2048

def proofParents (start depth : Nat) (nodes : List Node) : Walk (List Node) := do
  let mut current := nodes
  for _ in List.range' start depth do current ← FlatProtocol.parents current
  return current

theorem reference_parent (xs : List Node) (sorted : Sorted xs) :
    FlatProtocol.parents xs = stream (takeBack 32) parentHash xs := by
  change MerkleFrontier.reference (takeBack 32) parentHash xs xs.zipIdx none [] = _
  rw [reference_eq,indexed_exact xs sorted]
  simp [stream]

theorem proofParents_eq (start d : Nat) (xs : List Node) (first : Frontier d xs) :
    proofParents start d xs = (do
      let (top,_) ← visit (takeBack 32) parentHash d xs
      pure top) := by
  induction d generalizing start xs with
  | zero => simp [proofParents,visit]
  | succ d ih =>
    have step : proofParents start (d+1) xs = (do
        let ys ← stream (takeBack 32) parentHash xs
        proofParents (start+1) d ys) := by
      simp only [proofParents,List.range'_succ,List.forIn_cons,bind_assoc,pure_bind,
        reference_parent xs first.strict]
    rw [step,visit]
    simp only [stream,bind_assoc,pure_bind]
    apply paired_continue
    intro pairs eq
    exact ih (start+1) _ (MerkleFrontier.next first (higher_keys parentHash eq))

private theorem lookups (xs : List Nat) (f : Nat → Option Bytes) (ys : List Bytes)
    (ok : xs.mapM f = some ys) :
    xs.mapM (fun i => liftM (f i)) = (pure ys : Walk (List Bytes)) := by
  induction xs generalizing ys with
  | nil =>
    simp at ok
    simp [← ok]
  | cons x xs ih =>
    cases h : f x with
    | none => simp [List.mapM_cons,h] at ok
    | some v =>
      cases k : xs.mapM f with
      | none => simp [List.mapM_cons,h,k] at ok
      | some rest =>
        have eq : (liftM (some v) : Walk Bytes) = pure v := rfl
        simp [List.mapM_cons,h,k] at ok
        simp [List.mapM_cons,h,eq,ih rest k,← ok]

theorem unfold_rows (v : FlatProtocol.Level) (root : Bytes) (qs : List Nat) :
    openRows v root (v.folds == 6) qs = (do
      let (leaves,rows) ← MerkleFrontier.collect (takeBack (8*v.words)) (v.folds == 6)
        v.words (positions qs) [] []
      let nodes ← proofParents 0 v.depth leaves.reverse
      guard (nodes == [(0,root)])
      let answers ← qs.mapM fun q => liftM (rows.lookup q)
      modify fun s => {s with events := .opening v qs answers :: s.events}) := by
  simp only [openRows,MerkleFrontier.collect,proofParents,MerkleFrontier.positions,
    _root_.Std.Legacy.Range.forIn_eq_forIn_range', _root_.Std.Legacy.Range.size,
    Nat.sub_zero,Nat.add_sub_cancel,Nat.div_one,bind_assoc,pure_bind]

theorem reference_open (v : FlatProtocol.Level) (root : Bytes) (qs : List Nat)
    (nonempty : qs ≠ []) (inside : ∀ q ∈ qs, q < 2^v.depth) :
    openRows v root (v.folds == 6) qs = (do
      let (rows,top,_) ← inspect takeBack v qs
      guard (top == [(0,root)])
      modify fun s => {s with events := .opening v qs (qs.map (pick rows)) :: s.events}) := by
  rw [unfold_rows,collect_eq]
  simp only [inspect,leafImages,bind_assoc,pure_bind,List.append_nil,List.reverse_reverse]
  apply fetch_continue
  intro rows keys
  have first : Frontier v.depth (rows.map (image (v.folds == 6) v.words)) := by
    apply selected _ nonempty inside
    simpa [indices,image,Function.comp_def] using keys
  rw [proofParents_eq _ _ _ first,lookups _ _ _ (restore_pick rows qs keys)]
  simp only [bind_assoc,pure_bind]

end Compact.Portable.ReaderOpening
