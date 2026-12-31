module
public import RustSignature.Native
public import LinkParallel.Checked
@[expose] public section
namespace RustSignature
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup FlatProtocol FlatSpec
open Compact.Portable RustPilot RustEval.Window RustLinksTape FatPointer.Wiring
open scoped FlatTranspose
open NativeWire (Ctx Point Prepared Reply Output)
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 550000

open WordDigits (Job)

def parallelRun (m : Machine) (ctx : Ctx) (selector columns reversed : Point) : LinkParallel.Run :=
  work m ctx (NativeWire.expected (NativeWire.elems selector))
    (NativeWire.expected (NativeWire.elems reversed))
    (LinkRun.asColumns (NativeWire.point columns))

theorem run_eq (m : Machine) (ctx : Ctx) (i : Input) (h : NativeInstance.Matches ctx i)
    (selector columns reversed : Point) (a : Job) (ha : a ∈ LinkParallel.jobs ctx) :
    parallelRun m ctx selector columns reversed a =
      LinkParallel.run m ctx selector columns reversed a := by
  apply worker m ctx i h _ _ _ a
  unfold LinkParallel.jobs at ha
  simpa using List.mem_map_of_mem (f := Prod.fst) ha

theorem transport {f g : LinkParallel.Run} {js : List Job} {out : Reply}
    (red : LinkParallel.Reduced f js out) (he : ∀ a ∈ js, f a = g a) :
    LinkParallel.Reduced g js out := by
  induction red with
  | empty => exact .empty
  | @one x v hx => exact .one ((he x (by simp)).symm.trans hx)
  | join _ _ hj ih ig =>
    exact .join (ih (fun a ha => he a (by simp [ha]))) (ig (fun a ha => he a (by simp [ha]))) hj
  | cancel _ ih => exact .cancel (ih (fun a ha => he a (by simp [ha])))
  | reorder perm _ ih => exact .reorder perm (ih (fun a ha => he a (perm.mem_iff.mp ha)))

theorem reduced_iff (m : Machine) (ctx : Ctx) (i : Input) (h : NativeInstance.Matches ctx i)
    (selector columns reversed : Point)
    (hs : selector.val.length = (shape i.s.signers.card).logCalls)
    (hp : reversed.val.length = (shape i.s.signers.card).logCalls) (out : Reply) :
    LinkParallel.Reduced (parallelRun m ctx selector columns reversed) (LinkParallel.jobs ctx) out ↔
      evaluate m ctx selector columns reversed = ok out := by
  rw [evaluate_eq m ctx i h,←LinkParallel.equivalent m ctx i h selector columns reversed hs hp]
  have same := run_eq m ctx i h selector columns reversed
  exact ⟨fun r => transport r same,fun r => transport r (fun a ha => (same a ha).symm)⟩

theorem parallel_checked (m : Machine) (host : m = laptopX86 ∨ m = laptopApple)
    (ctx : Ctx) (i : Input) (h : NativeInstance.Matches ctx i)
    (selector columns reversed : Point)
    (hs : selector.val.length = (shape i.s.signers.card).logCalls)
    (hc : columns.val.length = 18)
    (hp : reversed.val.length = (shape i.s.signers.card).logCalls) :
    ∃ out, (∀ z, LinkParallel.Reduced (parallelRun m ctx selector columns reversed)
        (LinkParallel.jobs ctx) z ↔ z = out) ∧
      evaluate m ctx selector columns reversed = ok out ∧
      NativeWire.decode out = (PathLink.tables (PathVector.view ctx.paths)).links i.s i.r (bytes i.hints)
        (selector.val.map RustPackDot.value) (columns.val.map RustPackDot.value)
        (reversed.val.map RustPackDot.value) := by
  obtain ⟨out,ho,hd⟩ := checked m host ctx i h selector columns reversed hs hc hp
  refine ⟨out,?_,ho,hd⟩
  intro z
  rw [reduced_iff m ctx i h selector columns reversed hs hp,ho]
  exact ⟨fun he => (LinkParallel.unok he).symm,fun he => by rw [he]⟩
end
end RustSignature
