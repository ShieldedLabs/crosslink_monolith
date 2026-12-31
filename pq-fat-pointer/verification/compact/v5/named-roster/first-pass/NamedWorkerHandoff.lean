module
public import NamedWorkerLink
public import Legacy.LinksOuter.Handoff

@[expose] public section
namespace NamedRoster.Signer
open Aeneas Aeneas.Std Result WP
open FlatSpec HistoricalProtocol HistoricalProtocol.Algebra
open HistoricalCompact.Portable.NativeInitial HistoricalCompact.Portable.LinkTape
open RustPackDot (value)
noncomputable section
set_option maxHeartbeats 1300000

/-- Sample both challenge batches before invoking the exact link-round reader.
    The native shape getter supplies the count at this boundary. -/
def readLinks (m : RustEval.Window.Machine) (ctx : RustInstance.Instance)
    (t : RustLinksTape.ops.Transcript) (log : Usize) : RustLinksTape.ReadReply := do
  let (selector,u) ← RustLinksTape.ops.samples t log
  let (cols,v) ← RustLinksTape.ops.samples u 18#usize
  RustLinksTape.verify_dot (coefficientCallback m ctx selector.deref cols.deref) v log ()

theorem read_links {ctx : RustInstance.Instance} {st rows hints : Bytes}
    (formed : Instance.Matches ctx st rows hints) (m : RustEval.Window.Machine)
    (t : RustLinksTape.ops.Transcript) (log : Usize)
    (d : Data (shape ctx.paths.val.length)) {raw : Bytes} {last : Cursor}
    (cap : ctx.paths.val.length ≤ 1024) (logEq : log.val = (shape ctx.paths.val.length).logCalls)
    (pending : Pending raw last t
      (d.selector.map Event.challenge ++ d.columns.map Event.challenge ++ RustLinksTape.lineEvents d)) :
    ∃ plans,
      (Solver.input ctx).paths.mapM (Prefix.fromPath (Prefix.packWords (Solver.input ctx).key)) = some plans ∧
      readLinks m ctx t log
        ⦃ (r,u) => RustLinksTape.Valid d raw last
          (Prefix.evaluate plans d.selector d.columns (Lite.reversePoint d)) r u ⦄ := by
  rw [List.append_assoc] at pending
  obtain ⟨selector,u,draw,sel,_,after⟩ :=
    RustLinksOuter.samples (d.nselector.trans logEq.symm) pending
  obtain ⟨cols,v,drawCols,col,_,afterCols⟩ :=
    RustLinksOuter.samples (n := 18#usize) d.ncolumns after
  have selectorView : NativeWire.point selector.deref = d.selector := by
    simpa only [NativeWire.point,alloc.vec.Vec.deref,Slice.from_val] using sel
  have colsView : NativeWire.point cols.deref = d.columns := by
    simpa only [NativeWire.point,alloc.vec.Vec.deref,Slice.from_val] using col
  obtain ⟨plans,ordered,proved⟩ :=
    link_checked formed m selector.deref cols.deref v log d cap logEq selectorView colsView afterCols
  refine ⟨plans,ordered,?_⟩
  change RustLinksTape.ops.samples t log = .ok (selector,u) at draw
  change RustLinksTape.ops.samples u 18#usize = .ok (cols,v) at drawCols
  rw [readLinks,draw,bind_ok]
  change spec (do
    let (cs,v') ← RustLinksTape.ops.samples u 18#usize
    RustLinksTape.verify_dot (coefficientCallback m ctx selector.deref cs.deref) v' log ()) _
  rw [drawCols,bind_ok]
  exact proved

end
end NamedRoster.Signer
