module
import all Init.Control.State
import all Init.Control.Option
public import WhirEvents

/-! Read the exact emitted events in order, leaving the entire suffix. -/
@[expose] public section
namespace Compact.Portable.WhirTape
open FlatProtocol FlatProtocol.Algebra
set_option maxHeartbeats 900000

theorem parse_draws (xs : Point) (rest : List Event) :
    (many xs.length sample).run (xs.map Event.challenge ++ rest) = some (xs,rest) := by
  unfold many
  induction xs with
  | nil => simp
  | cons x xs ih =>
    simp only [List.length_cons,List.range_succ_eq_map,List.mapM_cons,List.mapM_map,
      Function.comp_def,List.map_cons,List.cons_append]
    simp [sample,pop] at ih ⊢
    simp [ih]

theorem parse_values (xs : Point) (rest : List Event) :
    (many xs.length value).run (xs.map Event.value ++ rest) = some (xs,rest) := by
  unfold many
  induction xs with
  | nil => simp
  | cons x xs ih =>
    simp only [List.length_cons,List.range_succ_eq_map,List.mapM_cons,List.mapM_map,
      Function.comp_def,List.map_cons,List.cons_append]
    simp [value,pop] at ih ⊢
    simp [ih]

theorem parse_layer (xs : List Round) (rest : List Event) :
    (layer xs.length).run (xs.flatMap encode ++ rest) = some (xs,rest) := by
  unfold layer
  induction xs with
  | nil => simp
  | cons x xs ih =>
    simp only [List.length_cons,List.range_succ_eq_map,List.mapM_cons,List.mapM_map,
      Function.comp_def,List.flatMap_cons,encode,List.cons_append,List.nil_append]
    simp [sample,value,pop] at ih ⊢
    simp [ih]

end Compact.Portable.WhirTape
