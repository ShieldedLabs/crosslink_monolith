module
public import NamedWorkerEvaluate
public import Legacy.LinksProof.Run

@[expose] public section
namespace NamedRoster.Signer
open Aeneas Aeneas.Std Result WP
open FlatSpec HistoricalProtocol HistoricalProtocol.Algebra
open HistoricalCompact.Portable.NativeInitial HistoricalCompact.Portable.LinkTape
open RustPackDot (value)
noncomputable section
set_option maxHeartbeats 1500000
set_option maxRecDepth 2500

def tables (plans : List Plan) : Tables :=
  ⟨gateMap, fun _ _ _ => Prefix.evaluate plans⟩

theorem link_events (plans : List Plan) (g : Shape)
    (s : Statement) (r : Roster s) (hints : Bytes) (d : Data g) (tail : List Event) :
    (Prefix.links g plans).run (d.events ++ tail) =
      (Lite.decision d (Prefix.evaluate plans d.selector d.columns (Lite.reversePoint d))).map
        (fun out => (out,d.ring.map Event.challenge ++ tail)) := by
  exact Lite.link_run (tables plans) s r hints d tail

def coefficientCallback (m : RustEval.Window.Machine) (ctx : RustInstance.Instance)
    (selector cols : NativeWire.Point) : RustLinksTape.Eval Unit where
  call_once _ p := evaluateNative m ctx selector cols p

theorem reply_value (r : NativeWire.Reply) :
    RustLinksTape.evalView r = NativeWire.decode r := by
  cases r with
  | Err e => rfl
  | Ok p => rcases p with ⟨b,w⟩; rfl

theorem plans_exist {ctx : RustInstance.Instance} {st rows hints : Bytes}
    (formed : Instance.Matches ctx st rows hints) (id : Bytes) :
    ∃ plans, (Solver.input ctx).paths.mapM (Prefix.fromPath id) = some plans := by
  unfold Solver.input Compact.Portable.PathVector.view
  rw [List.mapM_map]
  let make := Prefix.fromPath id ∘ Compact.Portable.PathVector.project
  have defined : ∀ ps : List RustPaths.Path, (∀ p ∈ ps, p ∈ ctx.paths.val) →
      ∃ plans, ps.mapM make = some plans := by
    intro ps selected
    induction ps with
    | nil => exact ⟨[],rfl⟩
    | cons p ps ih =>
      obtain ⟨nameWords,present⟩ := admitted_finalizer formed p (selected p (by simp))
      have one : make p = some (RustSignature.reference id (erased p) nameWords) :=
        from_path id p nameWords present
      obtain ⟨plans,rest⟩ := ih (fun p mem => selected p (by simp [mem]))
      exact ⟨RustSignature.reference id (erased p) nameWords :: plans,by simp [List.mapM_cons,one,rest]⟩
  exact defined ctx.paths.val (fun _ h => h)

/-- The projected dot reader uses the release signer computations.
    The selector and column slices are those sampled by its caller. -/
theorem link_checked {ctx : RustInstance.Instance} {st rows hints : Bytes}
    (formed : Instance.Matches ctx st rows hints) (m : RustEval.Window.Machine)
    (selector cols : NativeWire.Point) (t : RustLinksTape.ops.Transcript) (log : Usize)
    (d : Data (shape ctx.paths.val.length)) {raw : Bytes} {last : Cursor}
    (cap : ctx.paths.val.length ≤ 1024) (logEq : log.val = (shape ctx.paths.val.length).logCalls)
    (sel : NativeWire.point selector = d.selector) (col : NativeWire.point cols = d.columns)
    (pending : Pending raw last t (RustLinksTape.lineEvents d)) :
    ∃ plans,
      (Solver.input ctx).paths.mapM (Prefix.fromPath (Prefix.packWords (Solver.input ctx).key)) = some plans ∧
      RustLinksTape.verify_dot (coefficientCallback m ctx selector cols) t log ()
        ⦃ (r,u) => RustLinksTape.Valid d raw last
          (Prefix.evaluate plans d.selector d.columns (Lite.reversePoint d)) r u ⦄ := by
  have selLength : selector.val.length = (shape ctx.paths.val.length).logCalls := by
    simpa [NativeWire.point,d.nselector] using congrArg List.length sel
  have colLength : cols.val.length = 18 := by
    simpa [NativeWire.point,d.ncolumns] using congrArg List.length col
  obtain ⟨plans,planned⟩ := plans_exist formed (Prefix.packWords (Solver.input ctx).key)
  refine ⟨plans,planned,?_⟩
  have room : 8 + (shape ctx.paths.val.length).logCalls ≤ Usize.max := by
    have width := (link_dimensions _ cap).2.1
    scalar_tac
  apply RustLinksTape.controller _ _ t log d logEq room pending
  intro p hp
  have plen : p.val.length = (shape ctx.paths.val.length).logCalls := by
    simpa [Lite.reversePoint,d.nrounds] using congrArg List.length hp
  obtain ⟨other,out,ordered,exec,correct⟩ :=
    checked_coefficients formed m selector cols p cap selLength plen colLength
  have eq : other = plans := Option.some.inj (ordered.symm.trans planned)
  rw [eq,sel,col,show NativeWire.point p = Lite.reversePoint d from hp] at correct
  change spec (evaluateNative m ctx selector cols p) _
  rw [exec,spec_ok,reply_value,correct]

end
end NamedRoster.Signer
