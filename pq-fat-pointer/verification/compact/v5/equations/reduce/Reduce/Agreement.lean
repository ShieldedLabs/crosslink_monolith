module
public import Reduce.Link
@[expose] public section
namespace RustReduceStack
open Aeneas Aeneas.Std Result WP FlatSpec FlatProtocol ScalarBridge RustPilot
open Compact.Portable Compact.Portable.NativeInitial
open Compact.Portable.NativeExit.Layout
noncomputable section
set_option maxHeartbeats 2500000
set_option maxRecDepth 2800

theorem nativeAgrees (cpu : RustGkrControl.Machine.Backend) (m : RustEval.Window.Machine)
    (host : m = RustEval.Window.laptopX86 ∨ m = RustEval.Window.laptopApple) :
    NativeExit.Reduce (native cpu m) := by
  apply reductionPrefix
  intro i ctx root earlier es b last digest z x rest formed seen g calls rho xs middle trace tail r t
    hmu hlanes hcalls cut live accepted
  apply gkrStages cpu m formed seen g calls rho xs middle trace tail r t hcalls cut live accepted
  intro q d suffix o u gkrCut reached compressed
  apply packStages cpu m formed seen g o u gkrCut reached compressed
  intro endCursor p tail point slices next packCut pending packed
  exact linkStages cpu m host formed seen g hmu hlanes point slices next packCut pending compressed packed

end
end RustReduceStack
