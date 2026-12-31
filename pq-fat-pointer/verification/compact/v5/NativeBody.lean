module
import all Init.Control.State
import all Init.Control.Option
import all TapeSchedule
import all WhirMovement
public import WhirReady

/-! The complete arithmetic body between the first scalar and WHIR is a
    chronological flow of front reads. The root table may be chosen
    arbitrarily here because this part never consults a Merkle root. -/
@[expose] public section
namespace Compact.Portable.NativeInitial
open FlatSpec FlatProtocol WhirFlow
set_option maxHeartbeats 1250000
set_option maxRecDepth 2300

def Segment (roots : Roots) (op : Walk Unit) : Prop :=
  ∀ c d : Cursor, c.ground = none → op.run c = some ((),d) → Travel roots c d

variable {roots : Roots}

theorem Segment.follow {first : Walk Unit} {second : Unit → Walk Unit}
    (before : Segment roots first) (after : Segment roots (second ())) :
    Segment roots (first >>= second) := by
  intro c d clean h
  obtain ⟨result,b,left,right⟩ := WhirTape.steps h
  cases result
  have started := before _ _ clean left
  exact started.then_ (after _ _ started.2 right)

theorem draws (n : Nat) : Segment roots (draw n) := by
  intro c d clean h
  rw [TapeOod.draw_run] at h
  rw [←(Prod.mk.inj (Option.some.inj h)).2]
  exact travelDraws n c (.inl clean)

theorem values (n : Nat) : Segment roots (readScalars n) :=
  fun _ _ clean h => travelValues clean h

theorem rounds (n width : Nat) : Segment roots (FlatProtocol.rounds n width) := by
  intro c d clean run
  apply WhirFlow.repeated (op := do readScalars width; draw 1) n _ clean
  · simpa only [FlatProtocol.rounds,TapeSchedule.repeatWalk,bind_assoc,pure_bind] using run
  · exact fun {_ _} clean step => Segment.follow (values width) (draws 1) _ _ clean step

theorem body (g : Shape) : Segment roots (TapeSchedule.body g) := by
  unfold TapeSchedule.body
  refine (draws (1+g.logCalls)).follow ?_
  refine (rounds g.logCalls 3).follow ?_
  refine (rounds 14 2).follow ?_
  refine (values 3).follow ?_
  refine (draws 4).follow ?_
  refine (values 2).follow ?_
  refine (draws 1).follow ?_
  refine (rounds 8 2).follow ?_
  refine (values 64).follow ?_
  refine (draws 64).follow ?_
  refine (rounds g.highLog 2).follow ?_
  refine (values 64).follow ?_
  refine (draws (g.logCalls+18)).follow ?_
  refine (rounds g.logCalls 2).follow ?_
  refine (values 32).follow ?_
  refine (draws 5).follow ?_
  refine (values g.groups).follow ?_
  exact draws 17

end Compact.Portable.NativeInitial
