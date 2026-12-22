module
import all Init.Control.State
import all Init.Control.Option
public import MerkleFrontier

/-! A streaming opening saves left/right pairs in their actual order,
    then hashes a complete level. The reference hashes as it scans.
    The only effect in this part of the traversal is reading a missing
    sibling, so even short inputs have exactly the same read order. -/
@[expose] public section
namespace Compact.Portable.MerkleFrontier
open FlatSpec FlatProtocol PhysicalTape

set_option maxHeartbeats 1000000
set_option maxRecDepth 2048

structure Branch where
  index : Nat
  left : Bytes
  right : Bytes

def orderPair (i : Nat) (x y : Bytes) : Branch :=
  if i%2 == 0 then ⟨i/2,x,y⟩ else ⟨i/2,y,x⟩

def entries (p : Branch) : List Node :=
  [(2*p.index,p.left), (2*p.index+1,p.right)]

def compress (hash : Bytes → Bytes) (p : Branch) : Node :=
  (p.index, hash (p.left ++ p.right))

theorem entries_order (i : Nat) (x y : Bytes) :
    entries (orderPair i x y) =
      if i%2 == 0 then [(i,x), (i ^^^ 1,y)] else [(i ^^^ 1,y),(i,x)] := by
  simp only [entries, orderPair, peer, beq_iff_eq]
  split <;> simp <;> omega

theorem compress_order (hash : Bytes → Bytes) (i : Nat) (x y : Bytes) :
    compress hash (orderPair i x y) =
      (i/2, hash (if i%2 == 0 then x ++ y else y ++ x)) := by
  unfold orderPair
  split <;> rfl

variable {M : Type → Type} [Monad M]

def fill (read : M Bytes) (request : Request) : M Branch := do
  let y ← match request.peer with
    | some z => pure z
    | none => read
  pure (orderPair request.number request.value y)

def stream (read : M Bytes) (hash : Bytes → Bytes) (nodes : List Node) : M (List Node) := do
  let pairs ← (scan nodes).mapM (fill read)
  pure (pairs.map (compress hash))

/-- Same zipIdx loop as the physical reference. An explicit initial
    state permits induction over a suffix of the iteration sequence. -/
def reference (read : M Bytes) (hash : Bytes → Bytes) (all : List Node)
    (xs : List (Node × Nat)) (previous : Option Nat) (start : List Node) : M (List Node) := do
  let mut prev := previous
  let mut acc := start
  for ((i,node),j) in xs do
    if prev == some (i/2) then continue
    prev := some (i/2)
    let sibling ← match all[j+1]? with
      | some (idx,val) => if idx == (i ^^^ 1) then pure val else read
      | none => read
    let pair := if i%2 == 0 then node ++ sibling else sibling ++ node
    acc := (i/2,hash pair) :: acc
  return acc.reverse

theorem reference_eq [LawfulMonad M] (read : M Bytes) (hash : Bytes → Bytes)
    (all : List Node) (xs : List (Node × Nat)) (prev : Option Nat) (acc : List Node) :
    reference read hash all xs prev acc = (do
      let pairs ← (indexed all xs prev).mapM (fill read)
      pure (acc.reverse ++ pairs.map (compress hash))) := by
  induction xs generalizing prev acc with
  | nil => simp [reference, indexed]
  | cons a xs ih =>
    obtain ⟨⟨i,x⟩,j⟩ := a
    unfold reference at *
    simp only [pure_bind] at ih
    simp only [List.forIn_cons, indexed]
    split
    · simp only [pure_bind, ih]
    · rw [List.mapM_cons]
      cases eq : all[j+1]? with
      | none =>
        simp only [choose, fill, bind_assoc, pure_bind, ih, List.reverse_cons,
          compress_order, List.map_cons, List.append_assoc, List.singleton_append]
      | some q =>
        obtain ⟨k,y⟩ := q
        by_cases same : (k == i ^^^ 1) = true <;>
          simp only [choose, fill, same, Bool.false_eq_true, ite_true, ite_false, bind_assoc, pure_bind,
            ih, List.reverse_cons, compress_order, List.map_cons, List.append_assoc,
            List.singleton_append]

/-- All native proof hashes remain explicit functions of the exact bytes. -/
def parentHash := Hash.hash "WHIR/node"

def layer (nodes : List Node) : Program (List Node) :=
  stream (PhysicalChecks.back PhysicalChecks.sibling) parentHash nodes

theorem layer_eq (nodes : List Node) (order : Sorted nodes) :
    layer nodes = PhysicalChecks.parents nodes := by
  change layer nodes = reference (PhysicalChecks.back PhysicalChecks.sibling)
    parentHash nodes nodes.zipIdx none []
  rw [reference_eq, indexed_exact nodes order]
  simp [layer, stream]

theorem layer_exact (nodes : List Node) (order : Sorted nodes) :
    Sim (layer nodes) (FlatProtocol.parents nodes) := by
  rw [layer_eq _ order]
  exact PhysicalChecks.parents_exact nodes

end Compact.Portable.MerkleFrontier
