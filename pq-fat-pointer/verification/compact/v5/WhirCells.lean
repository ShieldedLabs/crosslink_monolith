module
public import WhirReady
public import WhirFinal
public import NativeDeliver
public import NativeOpen

/-! The exact returned word vectors, including omitted zero prefixes,
    are read from the captured Merkle paths. Matching just the serialized
    payload would not suffice to prove equality of the leading words. -/
@[expose] public section
namespace Compact.Portable.WhirFlow
open Aeneas Aeneas.Std Result WP RustPilot FlatSpec FlatProtocol MerkleFrontier
open ReaderNonce ReaderTranscript ReaderOpening WhirBatch
set_option maxHeartbeats 1200000

variable {v : FlatProtocol.Level} {t u : T} {rs : ReaderPaths.Rows}
  {qs : List Nat} {raw : List Node} {history : List (List Node)}

private theorem relate (ys : List ReaderLeaves.Leaf) (xs : List Bytes)
    (proper : ∀ x ∈ xs, x.length = 8*v.words)
    (same : ys.map ReaderLeaves.values = xs.map (leafWords v.words (ReadStore.width v))) :
    List.Forall₂ (Cell v) ys xs := by
  induction ys generalizing xs with
  | nil =>
    cases xs with
    | nil => exact .nil
    | cons => contradiction
  | cons y ys ih =>
    cases xs with
    | nil => contradiction
    | cons x xs =>
      obtain ⟨h,rest⟩ := List.cons.inj same
      exact .cons ⟨proper x (by simp),h⟩ (ih xs (fun x h => proper x (by simp [h])) rest)

theorem cells (rec : Record t u rs v qs raw history) :
    List.Forall₂ (Cell v) rs.val (qs.map (pick raw)) := by
  obtain ⟨_,_,w⟩ := rec.stored
  apply relate
  · intro x hx
    obtain ⟨q,hq,rfl⟩ := List.mem_map.mp hx
    apply rec.sizes (q,pick raw q)
    apply chosen
    · rw [sorted_iff,rec.order]
      exact positions_strict qs
    · rw [rec.order,mem_positions]
      exact hq
  · have eq := w.result
    simpa only [ReaderPaths.returned,paths,List.map_map,Function.comp_def] using eq

end Compact.Portable.WhirFlow
