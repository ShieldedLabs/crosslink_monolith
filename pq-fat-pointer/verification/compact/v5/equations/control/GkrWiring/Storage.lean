module
public import GkrWiring.Powers
/-! The first 1,152 coefficients carry the 18 memory limbs. The reverse
    pass returns 372 words of 32 bits. The last 4,480 entries are zero. -/
@[expose] public section
namespace RustGkrControl.Physical
open Aeneas Aeneas.Std alloc.vec ScalarBridge FlatProtocol
open FlatTranspose
open RustWide (toE ofE)
noncomputable section
set_option maxHeartbeats 1500000

def entries (adj : Store) (mem : List E) (beta : E) : List E :=
  ((List.range 11904).map fun i => flatten adj i + memWeights (readSlice mem) beta i) ++
    List.replicate 4480 0

theorem entries_length (adj : Store) (mem : List E) (beta : E) :
    (entries adj mem beta).length = 16384 := by
  rw [entries,List.length_append,List.length_map,List.length_range,List.length_replicate]

theorem memory_eq (m : List E) (hm : m.length = 4) (beta : E) (i : Nat) :
    memWeights (readSlice (weights m)) beta i = memWeights (basis m) beta i := by
  unfold memWeights
  by_cases inside : i < 1152
  · have index : i/64/2 < 2^m.length := by rw [hm]; omega
    have eq : readSlice (weights m) (i/64/2) = basis m (i/64/2) :=
      basis_exact m _ index
    rw [ite_eq_left inside,ite_eq_left inside,limbBase,limbBase,eq]
  · rw [ite_eq_right inside,ite_eq_right inside]

theorem padded (n pad i : Nat) (f : Nat → E) (hi : i < n + pad) :
    readSlice ((List.range n).map f ++ List.replicate pad 0) i =
      if i < n then f i else 0 := by
  have size : i < ((List.range n).map f ++ List.replicate pad 0).length := by
    rw [List.length_append,List.length_map,List.length_range,List.length_replicate]
    exact hi
  rw [readSlice,List.getElem?_eq_getElem size,Option.getD_some]
  split
  · rw [List.getElem_append_left (by rw [List.length_map,List.length_range]; omega),
      List.getElem_map,List.getElem_range]
  · rw [List.getElem_append_right (by rw [List.length_map,List.length_range]; omega),
      List.getElem_replicate]

theorem entries_read (adj : Store) (m : List E) (hm : m.length = 4)
    (beta : E) (i : Nat) (hi : i < 16384) :
    readSlice (entries adj (weights m) beta) i =
      flatten adj i + memWeights (basis m) beta i := by
  rw [entries,padded _ _ i _ hi,memory_eq _ hm]
  split
  · rfl
  · rename_i low
    rw [flatten,ite_eq_right low,memWeights,ite_eq_right (show ¬i < 1152 by omega),add_zero]

def stored (adj : Store) (mem : List E) (beta : E) : Vec ops.F192 :=
  Vec.from ((entries adj mem beta).map ofE) (by
    rw [List.length_map,entries_length]
    scalar_tac)

theorem stored_data (adj : Store) (mem : List E) (beta : E) :
    (stored adj mem beta).deref.val.map toE = entries adj mem beta := by
  simp only [Vec.deref,Slice.from_val,stored,Vec.from_val,List.map_map,
    Function.comp_def,RustGkrLayer.canonical,List.map_id_fun',id_eq]

theorem stored_length (adj : Store) (mem : List E) (beta : E) :
    (stored adj mem beta).val.length = 16384 := by
  rw [stored,Vec.from_val,List.length_map,entries_length]

end
end RustGkrControl.Physical
