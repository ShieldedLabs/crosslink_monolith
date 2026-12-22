module
public import Stack.Agreement
@[expose] public section
namespace RustStackIntro
open FlatProtocol FlatProtocol.Algebra

/-- The remainder of the independent compression program after the selector rounds. -/
def afterCalls (tables : Tables) (active : Nat) (rho claim : Scalar) (callPoint : Point) :
    Read (Point × Point) := do
  let gates ← layer 14
  let x ← value
  let y ← value
  let z ← value
  guard (fold gates claim == (mul x y ^^^ z))
  let mem ← many 4 sample
  let limbs ← many 2 value
  let beta ← sample
  let linear := tables.gates rho (gates.map Round.t) mem beta
  let bias := linear #[] 1
  let weight := sum ((List.range active).map (atIndex callPoint))
  let words ← layer 8
  let p := words.map Round.t
  let slices ← many 64 value
  let start := mul weight bias ^^^ poly ([x,y,z] ++ limbs) beta
  let row := (List.range 256).flatMap fun i => slices.map (mul (atIndex p i))
  guard (fold words start == linear row.toArray 0)
  return (p ++ callPoint, slices)

theorem compression_begins (tables : Tables) (g : Shape) (active : Nat) :
    compression tables g active = (do
      let rho ← sample
      let selector ← many g.logCalls sample
      let (claim,calls) ← specification selector 0 []
      afterCalls tables active rho claim calls.reverse) := by
  unfold compression specification afterCalls
  simp only [bind_assoc, pure_bind]

end RustStackIntro
