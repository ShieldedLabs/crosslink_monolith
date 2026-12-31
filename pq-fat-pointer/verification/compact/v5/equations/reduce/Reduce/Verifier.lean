module
public import Reduce.Agreement
public import NativeSecond

/-! The admitted v5 packet traverses both physical passes. The checked
    standalone entry and the caller-pinned entry use the same concrete
    extraction of the reduction and WHIR. -/
@[expose] public section
namespace Compact.Portable.NativeFlat
open Aeneas Aeneas.Std Result WP RustPilot FlatSpec FlatProtocol FlatContract
open NativeExit RustReduceStack
noncomputable section

def x86 := native .x86 RustEval.Window.laptopX86
def apple := native .apple RustEval.Window.laptopApple

theorem x86_agrees : Reduce x86 := nativeAgrees _ _ (.inl rfl)
theorem apple_agrees : Reduce apple := nativeAgrees _ _ (.inr rfl)

theorem standalone (cpu : RustGkrControl.Machine.Backend) (m : RustEval.Window.Machine)
    (host : m = RustEval.Window.laptopX86 ∨ m = RustEval.Window.laptopApple)
    (statement packet : Slice U8) :
    NativeEntry.verify (pass (NativeExit.callbacks (native cpu m))) statement packet ⦃ result =>
      result = Compact.verify FlatProtocol.cfg ⟨bytes statement,bytes packet⟩ ⦄ :=
  NativeExit.standalone _ (nativeAgrees cpu m host) statement packet

theorem accepts (cpu : RustGkrControl.Machine.Backend) (m : RustEval.Window.Machine)
    (host : m = RustEval.Window.laptopX86 ∨ m = RustEval.Window.laptopApple)
    (statement packet : Slice U8) :
    NativeEntry.verify (pass (NativeExit.callbacks (native cpu m))) statement packet ⦃ result =>
      result = true ↔ Accepts candidate FlatProtocol.cfg ⟨bytes statement,bytes packet⟩ ⦄ :=
  NativeExit.accepts _ (nativeAgrees cpu m host) statement packet

theorem delivered (cpu : RustGkrControl.Machine.Backend) (m : RustEval.Window.Machine)
    (host : m = RustEval.Window.laptopX86 ∨ m = RustEval.Window.laptopApple)
    (expected : Slice U8) (pin : Bool) (statement packet : Slice U8) :
    NativeEntry.verifyFor (pass (NativeExit.callbacks (native cpu m))) expected pin statement packet ⦃ result =>
      result = true ↔ CallerCheck.Intended (bytes expected) pin FlatProtocol.cfg
        ⟨bytes statement,bytes packet⟩ ⦄ :=
  NativeExit.delivered _ (nativeAgrees cpu m host) expected pin statement packet

end
end Compact.Portable.NativeFlat
