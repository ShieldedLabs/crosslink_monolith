module
public import WhirDriver

/-! Every supported v5 signer and opening shape. The concrete reader
    and weight callbacks discharge Reads and Glue. The prior checked
    cursor, scalar claim, original digest and caller's basis are the
    sole data-dependent inputs beyond the public dimensions. -/
@[expose] public section
namespace Compact.Portable.WhirGlue
open Aeneas Aeneas.Std Result WP RustPilot alloc.vec ScalarBridge
open FlatSpec FlatProtocol FlatProtocol.Algebra WhirHost WhirDispatch
open RustWhirConfig.whir
set_option maxHeartbeats 1900000
set_option maxRecDepth 2300

variable {k : Nat} {seed tail root : Bytes} {first : Log} {p : WhirFlow.Input}
    {a c : Cursor} {es : List Event} {t : ReaderNonce.T}

theorem execute (plan : WhirFlow.Prepared k seed tail first p root a c es)
    (mu lanes : Usize) (hm : mu.val = (shape k).mu) (hw : lanes.val = (shape k).lanes)
    (claim : E) (digest : Root) (matchRoot : rootBytes digest = root)
    (active : WhirFlow.Active tail t c) (b : Basis) (basis : Weight)
    (applies : Applies b (shape k).mu basis) (cfg : WhirConfig)
    (config : ReaderWhirConfig.agrees (shape k).mu cfg) :
    Agrees (WhirFlow.image p (kept (shape k).mu)) p.first
      (Run (driver b) (fresh t) mu lanes claim digest cfg)
      ((Algebra.whir (shape k) (scalar claim) basis).run es) := by
  obtain ⟨lo,hi⟩ := plan.valid
  obtain ⟨range,width⟩ := ReaderLevel.signer_bounds k lo hi
  let m := WhirFlow.image p (kept (shape k).mu)
  have tape : Tape m.authorized (levels (shape k)) (m.digest digest) es := by
    rw [show m.digest digest = root from matchRoot]
    exact plan.tape
  obtain ⟨empty,unused⟩ := fresh_ok t (shape k).mu
  have done := plan.ready active
  have cur : At m p.first (fresh t) [] [] es := ⟨⟨empty,unused,done⟩,done.seen⟩
  have callbacks : WhirHost.Reads (driver b) m (shape k) p.first :=
    WhirFlow.reads k lo hi p (kept (shape k).mu) (driver b)
  have ops : Equations (driver b) m (shape k) p.first basis :=
    WhirFold.equations k lo hi RustNonce.TranscriptVerifierError.MultilinearSize
      (WhirFlow.read (driver b)) m p.first basis (glue _ range p b basis applies)
  exact WhirHost.equations callbacks ops ⟨range,width,hm,hw⟩ cfg config claim digest tape cur

theorem checked (plan : WhirFlow.Prepared k seed tail first p root a c es)
    (mu lanes : Usize) (hm : mu.val = (shape k).mu) (hw : lanes.val = (shape k).lanes)
    (claim : E) (digest : Root) (matchRoot : rootBytes digest = root)
    (active : WhirFlow.Active tail t c) (b : Basis) (basis : Weight)
    (applies : Applies b (shape k).mu basis) (cfg : WhirConfig)
    (config : ReaderWhirConfig.agrees (shape k).mu cfg) :
    WhirFlow.finish (Run (driver b) (fresh t) mu lanes claim digest cfg) ⦃ result =>
      WhirFlow.Decision first result ((Algebra.whir (shape k) (scalar claim) basis).run es) ⦄ := by
  rw [←plan.record]
  exact WhirFlow.agreed_finish
    (execute plan mu lanes hm hw claim digest matchRoot active b basis applies cfg config)

end Compact.Portable.WhirGlue
