module
public import DigestWindow.Native
@[expose] public section
namespace LinkParallel
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup FlatProtocol FlatSpec
open Compact.Portable RustLinksTape FatPointer.Wiring
open NativeWire (Point Ctx Reply Output Coefficients pack reply)
open WordDigits (Job)
open scoped FlatTranspose
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 500000

abbrev Pair := NativeWire.F × Coefficients

/-- The `try_reduce` closure uses scalar addition for the bias and
each of the eighteen row positions. -/
def Joined (x y z : Pair) :=
  RustWide.add x.1 y.1 = ok z.1 ∧ ∀ j : Col,
    RustWide.add (RustEval.get x.2 j) (RustEval.get y.2 j) = ok (RustEval.get z.2 j)

theorem at_pack (x : Amount) (j : Col) :
    RustEval.get (pack x).2 j = RustWide.ofE (x.2 j) := by
  simp only [pack,RustEval.get,Std.Array.from_val,List.getElem_ofFn]

theorem joined (x y : Amount) : Joined (pack x) (pack y) (pack (x+y)) := by
  constructor
  · rw [RustWide.add_ok];rfl
  · intro j
    rw [at_pack,at_pack,at_pack,RustWide.add_ok];rfl

theorem inject {x y : NativeWire.F} (h : ok x = ok y) : x = y := by
  exact congrArg (fun t : Result NativeWire.F => match t.match with | .ok z => z | _ => x) h

theorem unique (x y z u : Pair) (a : Joined x y z) (b : Joined x y u) : z = u := by
  refine Prod.ext (inject (a.1.symm.trans b.1)) ?_
  rw [Std.Array.eq_iff]
  apply List.ext_getElem
  · rw [z.2.property,u.2.property]
  · intro i hi _
    have h : i < 18 := by rw [z.2.property] at hi; exact hi
    exact inject ((a.2 ⟨i,h⟩).symm.trans (b.2 ⟨i,h⟩))

theorem init :
    RustLinksTape.ops.F192.ZERO = ok (pack 0).1 ∧
    ∀ j : Col, RustLinksTape.ops.F192.ZERO = ok (RustEval.get (pack 0).2 j) := by
  constructor
  · rfl
  · intro j; rw [at_pack]; rfl

end
end LinkParallel
