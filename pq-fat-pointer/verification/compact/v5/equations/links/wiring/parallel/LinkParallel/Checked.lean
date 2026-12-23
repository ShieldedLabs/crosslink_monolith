module
public import LinkParallel.Total
@[expose] public section
namespace LinkParallel
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup FlatProtocol FlatSpec
open RustEval.Window
open Compact.Portable RustLinksTape FatPointer.Wiring
open NativeWire (Point Ctx Reply Output Coefficients pack reply)
open WordDigits (Job)
open scoped FlatTranspose
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 500000

theorem unok {x y : Reply} (h : ok x = ok y) : x = y :=
  congrArg (fun t : Result Reply => match t.match with | .ok z => z | _ => x) h

theorem equivalent (m : Machine) (ctx : Ctx) (i : Input) (h : NativeInstance.Matches ctx i)
    (selector columns reversed : Point)
    (hs : selector.val.length = (shape i.s.signers.card).logCalls)
    (hp : reversed.val.length = (shape i.s.signers.card).logCalls) (out : Reply) :
    Reduced (run m ctx selector columns reversed) (jobs ctx) out ↔
      DigestWindow.evaluate m ctx selector columns reversed = ok out := by
  rw [sequential m ctx i h selector columns reversed hs hp]
  constructor
  · intro red;rw [ordered _ red]
  · intro eq
    rw [←unok eq]
    exact possible _ _ (total m ctx i h selector columns reversed hs hp)

theorem checked (m : Machine) (host : m = laptopX86 ∨ m = laptopApple)
    (ctx : Ctx) (i : Input) (h : NativeInstance.Matches ctx i)
    (selector columns reversed : Point)
    (hs : selector.val.length = (shape i.s.signers.card).logCalls)
    (hc : columns.val.length = 18)
    (hp : reversed.val.length = (shape i.s.signers.card).logCalls) :
    ∃ out, (∀ z, Reduced (run m ctx selector columns reversed) (jobs ctx) z ↔ z = out) ∧
      DigestWindow.evaluate m ctx selector columns reversed = ok out ∧
      NativeWire.decode out = (PathLink.tables (PathVector.view ctx.paths)).links i.s i.r (RustPilot.bytes i.hints)
        (selector.val.map RustPackDot.value) (columns.val.map RustPackDot.value)
        (reversed.val.map RustPackDot.value) := by
  obtain ⟨out,ho,hd⟩ := DigestWindow.checked m host ctx i h selector columns reversed hs hc hp
  refine ⟨out,?_,ho,hd⟩
  intro z
  rw [equivalent m ctx i h selector columns reversed hs hp,ho]
  exact ⟨fun he => (unok he).symm,fun he => by rw [he]⟩
end
end LinkParallel
