module
public import Eq.Agreement
@[expose] public section
namespace RustEqChecked
open Aeneas Aeneas.Std Result WP ScalarBridge FlatProtocol
open RustWide (toE)
noncomputable section

def value (x : F) := scalar (toE x)

theorem weightValues (point table : List F)
    (agreement : table.map toE = weights (point.map toE)) :
    table.map value = (List.range (2^point.length)).map (Algebra.atIndex (point.map value)) := by
  have size : table.length = 2^point.length := by
    simpa only [List.length_map,weights_length] using congrArg List.length agreement
  apply List.ext_getElem
  · simpa using size
  · intro index left right
    simp only [List.getElem_map, List.getElem_range]
    have i : index < (weights (point.map toE)).length := by
      rw [← agreement,List.length_map]
      exact lt_of_lt_of_eq left (List.length_map value)
    have entry : toE (table[index]'(by simpa only [List.length_map] using left)) =
        (weights (point.map toE))[index]'i := by
      calc
        _ = (table.map toE)[index]'(by simpa only [List.length_map] using left) :=
          (List.getElem_map ..).symm
        _ = _ := List.getElem_of_eq agreement _
    unfold value
    rw [entry,weights_correct _ index i,List.map_map]
    simp [Algebra.atIndex, Function.comp_def]

theorem valuesChecked (point : Slice F) (width : point.val.length < System.Platform.numBits) :
    spec (eq_table_checked point) fun out =>
      out.val.map value = (List.range (2^point.val.length)).map (Algebra.atIndex (point.val.map value)) :=
  spec_mono (checked point width) fun out h => weightValues point.val out.val h

end
end RustEqChecked
