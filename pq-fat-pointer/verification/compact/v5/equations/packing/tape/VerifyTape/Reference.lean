module
import all Init.Control.State
import all Init.Control.Option
public import Pack.Plan
public import GkrTape.Reference
public import VerifyTape.Weights
@[expose] public section
namespace RustPackTape
open FlatSpec FlatProtocol FlatProtocol.Algebra
open Compact.Portable Compact.Portable.PackTape
set_option maxHeartbeats 1300000
set_option maxRecDepth 2700

def PackTape.Data.check {g : Shape} (p : Data g) (opening slices : Point) : Bool :=
  fold p.rounds (dot p.random slices) ==
    mul (mle (Compact.Packing.strips g.groups g.blockLog opening) (p.rounds.map Round.t))
      (dot p.random p.slices)

def PackTape.Data.output {g : Shape} (p : Data g) (opening : Point) : Point × Point :=
  (opening.take 6 ++ (opening.drop 8).take g.blockLog ++ p.rounds.map Round.t, p.slices)

theorem reference {g : Shape} (p : Data g) (opening slices : Point) (tail : List Event) :
    (Algebra.pack g opening slices).run (p.events ++ tail) =
      if PackTape.Data.check p opening slices then some (PackTape.Data.output p opening,tail) else none := by
  have draw := NativeInitial.draw_events p.random
    (p.rounds.flatMap WhirTape.encode ++ (p.slices.map Event.value ++ tail))
  have rounds := RustGkrTape.read_layer_events p.rounds (p.slices.map Event.value ++ tail)
  have values := RustGkrTape.read_value_events p.slices tail
  rw [p.randomCount] at draw
  rw [p.roundCount] at rounds
  rw [p.sliceCount] at values
  unfold Algebra.pack PackTape.Data.events PackTape.Data.check PackTape.Data.output
  simp only [List.append_assoc, StateT.run_bind, draw, rounds, values, Option.bind_eq_bind, Option.bind]
  by_cases check : fold p.rounds (dot p.random slices) ==
      mul (mle (Compact.Packing.strips g.groups g.blockLog opening) (p.rounds.map Round.t))
        (dot p.random p.slices)
  · simp [Compact.Packing.strips] at check
    simp [Compact.Packing.strips, check, guard, StateT.run_pure]
  · simp [Compact.Packing.strips] at check
    simp [Compact.Packing.strips, check, guard]

end RustPackTape
