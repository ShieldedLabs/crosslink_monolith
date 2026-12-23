module
import all Init.Control.State
import all Init.Control.Option
public import NativeInstance

/-!
The finite reduction before WHIR. Each successful result retains the
unconsumed events, the claim and the exact basis function on all points.
-/
@[expose] public section
namespace Compact.Portable.NativeReduce
open Aeneas Aeneas.Std RustPilot
open FlatSpec FlatProtocol FlatProtocol.Algebra
set_option maxHeartbeats 1100000

/-- Event semantics of flat::reduce_stack. The first event checks the root
    tag. The concrete digest equality is carried separately by the plan. -/
def reduce (tables : Tables) (g : Shape) (s : Statement) (r : Roster s) (hints : Bytes) :
    Algebra.Read (Scalar × Weight) := do
  Algebra.root
  let z ← many g.mu sample
  let ood ← value
  let (q,raw) ← compression tables g (561*s.signers.card)
  let (p,slices) ← pack g q raw
  let claims ← link tables g s r hints
  let random ← many 16 sample
  let alpha ← sample
  return ring p slices random alpha (claims ++ [(z,ood)])

theorem factor (tables : Tables) (g : Shape) (s : Statement) (r : Roster s) (hints : Bytes) :
    Algebra.equations tables g s r hints =
      (do let (claim,basis) ← reduce tables g s r hints
          whir g claim basis) := by
  simp only [Algebra.equations,reduce,bind_assoc,pure_bind]

def beforeWhir (i : Input) : Algebra.Read (Scalar × Weight) :=
  reduce Algebra.tables (shape i.s.signers.card) i.s i.r (bytes i.hints)

/-- The implementation may use the path table built by the extracted
    constructor, without rebuilding the path entries from the statement. -/
theorem from_instance (i : Input) (ctx : RustInstance.Instance) (h : NativeInstance.Matches ctx i) :
    reduce (PathLink.tables (PathVector.view ctx.paths)) (shape i.s.signers.card)
      i.s i.r (bytes i.hints) = beforeWhir i := by
  have same (g : Shape) (n : Nat) :
      compression (PathLink.tables (PathReader.expected i)) g n = compression Algebra.tables g n := rfl
  simp only [beforeWhir,h.paths,reduce,same,PathLink.link_eq]

/-- The signer count and statement seed are fixed by construction. -/
theorem events (i : Input) (ctx : RustInstance.Instance) (h : NativeInstance.Matches ctx i) :
    readFrom ctx.paths.val.length (rootBytes ctx.seed) (bytes i.tail) = i.events := by
  have count : (bytes i.hints).length / 80 = i.s.signers.card := by rw [i.count]; omega
  rw [h.count,h.seed,Standard.contents,i.statement,i.roster,Input.events,readEvents,count]
  rfl

theorem result (i : Input) (es : List Event) :
    Compact.equations i.s i.r (bytes i.hints) es =
      match (beforeWhir i).run es with
      | none => false
      | some ((target,basis),rest) =>
        Compact.exhausted ((whir (shape i.s.signers.card) target basis).run rest) := by
  rw [Compact.equations,factor]
  change Compact.exhausted ((beforeWhir i >>= _).run es) = _
  cases h : (beforeWhir i).run es with
  | none => simp [h,Compact.exhausted]
  | some z =>
    obtain ⟨⟨t,b⟩,rest⟩ := z
    simp [h]

end Compact.Portable.NativeReduce
