module
import all Legacy.TapeBufferReader
public import NamedRustLinks.Funs
public import NamedWorkerCoverage

@[expose] public section
namespace NamedRustLinks
open Aeneas Aeneas.Std Result WP alloc.vec FlatSpec HistoricalProtocol
open HistoricalCompact.Portable HistoricalCompact.Portable.NativeInitial
open HistoricalCompact.Portable.LinkTape
open NamedRoster NamedRoster.Reduction
open RustPackDot (value)
noncomputable section
set_option maxHeartbeats 1800000

open Classical in
@[instance_reducible] def wired (m : RustEval.Window.Machine) (ctx : RustInstance.Instance) :
    Reader where
  evaluate paths rand point columns key table :=
    if table = RustEqChecked.eq_table_checked then
      Signer.evaluateNative m { ctx with paths := Vec.from paths.val paths.property, key := key }
        rand columns.to_slice point
    else fail .panic

abbrev callback [Reader] :=
  verify.closure.Insts.CoreOpsFunctionFnOnceTupleShared3SliceF192ResultPairF192ArrayF19218VerifierError

def run (m : RustEval.Window.Machine) (ctx : RustInstance.Instance) (t : ops.Transcript) :=
  @verify (wired m ctx) t (embed ctx)

theorem call (m : RustEval.Window.Machine) (ctx : RustInstance.Instance)
    (rand : Vec ops.F192) (columns : Row) (point : Slice ops.F192) :
    (@callback (wired m ctx)).call_once (embed ctx,rand,columns) point =
      Signer.evaluateNative m ctx rand.deref columns.to_slice point := by
  classical
  change ((if RustEqChecked.eq_table_checked = RustEqChecked.eq_table_checked then
      Signer.evaluateNative m
        { ctx with paths := Vec.from ctx.paths.deref.val ctx.paths.deref.property, key := ctx.key }
        rand.deref columns.to_slice point else fail .panic) : Result Reply) = _
  rw [ite_eq_left rfl]
  have paths : Vec.from ctx.paths.deref.val ctx.paths.deref.property = ctx.paths := by
    apply Vec.ext
    rw [Vec.from_val,Vec.deref,Slice.from_val]
  rw [paths]

/-- For the exact captured paths, key and equality table, every modeled Rayon
    completion has the same output as the callback in the projected entry. -/
theorem callback_dispatches {ctx : RustInstance.Instance} {st rows hints : FlatSpec.Bytes}
    (formed : NamedRoster.Instance.Matches ctx st rows hints) (m : RustEval.Window.Machine)
    (rand : Vec ops.F192) (columns : Row) (p : Slice ops.F192)
    (cap : ctx.paths.val.length ≤ 1024)
    (selectorSize : rand.deref.val.length = (shape ctx.paths.val.length).logCalls)
    (pointSize : p.val.length = (shape ctx.paths.val.length).logCalls)
    (out : NativeWire.Reply) :
    SignerDispatch.Reduced (Signer.dispatched m ctx rand.deref columns.to_slice p)
      ctx.paths.val.zipIdx out ↔
      (@callback (wired m ctx)).call_once (embed ctx,rand,columns) p = ok out := by
  rw [call]
  exact Signer.dispatch_agrees formed m rand.deref columns.to_slice p cap selectorSize pointSize out

/-- The source-projected entry performs both challenge draws and its checked
    array conversion before invoking the Rust link-round controller. -/
theorem checked {ctx : RustInstance.Instance} {st rows hints raw : FlatSpec.Bytes}
    (formed : NamedRoster.Instance.Matches ctx st rows hints) (m : RustEval.Window.Machine)
    (t : ops.Transcript) (log : Usize) (d : Data (shape ctx.paths.val.length))
    {last : Cursor} (cap : ctx.paths.val.length ≤ 1024)
    (get : getters.log ctx = ok log) (logEq : log.val = (shape ctx.paths.val.length).logCalls)
    (pending : Pending raw last t
      (d.selector.map Event.challenge ++ d.columns.map Event.challenge ++ RustLinksTape.lineEvents d)) :
    ∃ plans,
      (Solver.input ctx).paths.mapM (Prefix.fromPath (Prefix.packWords (Solver.input ctx).key)) =
          some plans ∧
      run m ctx t ⦃ (r,u) => RustLinksTape.Valid d raw last
        (Prefix.evaluate plans d.selector d.columns (Lite.reversePoint d)) r u ⦄ := by
  let _ : Reader := wired m ctx
  rw [List.append_assoc] at pending
  obtain ⟨rand,u,draw,sel,randLen,after⟩ :=
    RustLinksOuter.samples (d.nselector.trans logEq.symm) pending
  obtain ⟨v,w,drawCols,col,capCols,afterCols⟩ :=
    RustLinksOuter.samples (n := 18#usize) d.ncolumns after
  let columns : Row := Std.Array.from v.val capCols
  have rr : NativeWire.point rand.deref = d.selector := by
    simpa only [NativeWire.point,Vec.deref,Slice.from_val] using sel
  have cc : NativeWire.point columns.to_slice = d.columns := by
    simpa only [NativeWire.point,columns,Std.Array.to_slice,Slice.from_val,Std.Array.from_val] using col
  obtain ⟨plans,chosen⟩ :=
    Signer.plans_exist formed (Prefix.packWords (Solver.input ctx).key)
  refine ⟨plans,chosen,?_⟩
  have get' : NamedRustLinks.Instance.log (embed ctx) = ok log := get
  change ops.samples t log = ok (rand,u) at draw
  change ops.samples u 18#usize = ok (v,w) at drawCols
  have handoff : run m ctx t = RustLinksTape.verify_dot callback w log (embed ctx,rand,columns) := by
    simp only [run,verify,get',bind_ok,draw,uncurry_apply_pair,IO,drawCols,
      Array.Insts.CoreConvertTryFromVecVec.try_from,dite_eq_left capCols,core.result.Result.unwrap]
    rfl
  rw [handoff]
  have room : 8 + (shape ctx.paths.val.length).logCalls ≤ Usize.max := by
    have width := (Signer.link_dimensions _ cap).2.1
    scalar_tac
  apply RustLinksTape.controller _ _ w log d logEq room afterCols
  intro p hp
  have plen : p.val.length = (shape ctx.paths.val.length).logCalls := by
    simpa [Lite.reversePoint,d.nrounds] using congrArg List.length hp
  have exactRand : rand.deref.val.length = (shape ctx.paths.val.length).logCalls := by
    simpa [Vec.deref,Slice.from_val,randLen] using logEq
  have exactCols : columns.to_slice.val.length = 18 := by
    simp [columns,Std.Array.to_slice,Slice.from_val,Std.Array.from_val,capCols]
  obtain ⟨other,out,ordered,exec,correct⟩ :=
    Signer.checked_coefficients formed m rand.deref columns.to_slice p cap exactRand plen exactCols
  have eq : other = plans := Option.some.inj (ordered.symm.trans chosen)
  rw [eq,rr,cc,show NativeWire.point p = Lite.reversePoint d from hp] at correct
  rw [call,exec,spec_ok,Signer.reply_value,correct]

end
end NamedRustLinks
