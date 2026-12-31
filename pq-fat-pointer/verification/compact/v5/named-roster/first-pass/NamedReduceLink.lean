module
import all Legacy.TapeBufferReader
public import NamedReduceFinish

@[expose] public section
namespace NamedRoster.Reduction
open Aeneas Aeneas.Std Result WP FlatSpec HistoricalProtocol ScalarBridge
open HistoricalCompact.Portable HistoricalCompact.Portable.NativeInitial
open HistoricalCompact.Portable.NativeExit.Layout RustReduceStack
open HistoricalCompact.Portable.LinkTape
noncomputable section
set_option maxHeartbeats 2600000
set_option maxRecDepth 3200

variable {ctx : RustInstance.Instance} {raw seed root : Bytes} {earlier es : List Event}
local notation "sizeOf" => ctx.paths.val.length
local notation "geometryOf" => shape ctx.paths.val.length


def points : RustPackPoints.ops.HashLayout RustInstance.Instance :=
  ⟨getters.high_log,getters.block_log,getters.groups⟩

/-- The legacy reader takes three additional arguments that its replacement
    coefficient callback ignores. This specialization fixes those unused inputs. -/
private def argument : Statement := statementWire.symm ⟨List.replicate 238 0,by simp⟩

private def roster : Roster argument :=
  fun _ => memberWire.symm ⟨List.replicate 56 0,by simp⟩

private theorem dims {g : Shape} (b : Bounds g) {plans : List Algebra.Plan}
    {front suffix : List Event} {claims : List (Algebra.Point × Scalar)}
    (h : (Prefix.links g plans).run front = some (claims,suffix)) :
    claims.length = g.groups ∧ ∀ x ∈ claims, x.1.length = g.mu :=
  HistoricalCompact.Portable.NativeExit.Layout.link_dimensions b
    (tables := Signer.tables plans) (s := argument) (r := roster) (hints := []) h
theorem linkStages (cpu : RustGkrControl.Machine.Backend) (m : RustEval.Window.Machine)
    (c : Case ctx raw seed root earlier)
    (g : ops.StackShape) (hm : g.mu.val = (geometryOf).mu)
    (hl : g.n_lanes.val = (geometryOf).lanes)
    {start d : Cursor} {pre tail : List Event} {p : PackTape.Data geometryOf}
    (point slices : alloc.vec.Vec E) (t : rc)
    (cut : PackTape.Cut geometryOf start c.last d pre p tail)
    (pending : Pending raw c.last t tail)
    {q sr : Algebra.Point}
    (compressed : (Algebra.compression (Algebra.tables)
        geometryOf (561 * sizeOf)).run (c.rest ++ es) =
      some ((q,sr),pre ++ es))
    (packed : (Algebra.pack geometryOf q sr).run (pre ++ es) =
      some ((pointView point,pointView slices),tail ++ es)) :
    spec (@afterPack _ (callbacks cpu) (circuit m) ctx g c.digest (WhirFlow.vector c.z)
        (WhirFlow.element c.x) point slices t)
        (fun out => output c es (toExit out)) := by
  let _ : Callbacks := callbacks cpu
  obtain ⟨data,order,next⟩ := LinkTape.prepare cut pending
  have front : Pending raw c.last t
      (data.selector.map Event.challenge ++ data.columns.map Event.challenge ++ RustLinksTape.lineEvents data) := by
    simpa only [Data.events,Data.front,RustLinksTape.lineEvents,RustLinksTape.subsequent,List.append_assoc] using next
  obtain ⟨_,_,log,bl,ng,h,_,_,getLog,gbl,gn,gh,_,logEq,hbl,hn,hh,_,_⟩ :=
    getters_exact ctx c.supported
  obtain ⟨plans,chosen,checked⟩ := NamedRustLinks.checked c.formed m t log data c.supported.2 getLog logEq front
  have same : plans = c.plans := Option.some.inj (chosen.symm.trans c.ordered)
  subst plans
  let ev := Prefix.evaluate c.plans data.selector data.columns (Lite.reversePoint data)
  obtain ⟨⟨response,v⟩,run,answer⟩ := TapeBufferReader.found checked
  have ref := Signer.link_events c.plans geometryOf argument roster [] data es
  rw [← order] at ref
  change (Prefix.links geometryOf c.plans).run (tail ++ es) =
    (Lite.decision data ev).map (fun out => (out,data.ring.map Event.challenge ++ es)) at ref
  have rejectLink (bad : Lite.decision data ev = none) :
      output c es (.Err ()) := by
    apply reject c
    unfold remaining body
    simp only [StateT.run_bind,compressed,packed,Option.bind_eq_bind,Option.bind,ref,bad,Option.map_none]
  unfold afterPack
  change RustLinksTape.Valid data raw c.last ev response v at answer
  unfold RustLinksTape.Valid at answer
  cases head : Lite.head data ev with
  | none =>
    rw [head] at answer
    obtain ⟨e,rfl⟩ := answer
    have fail : (circuit m).verify_links ctx t = ok (.Err 1#u8,v) := by
      change mapResult id (NamedRustLinks.run m ctx t) = _
      simp [mapResult,run]
    rw [step_bad fail,spec_ok]
    apply rejectLink
    simp [Lite.decision,head]
  | some vals =>
    obtain ⟨p₀,a₀⟩ := vals
    rw [head] at answer
    obtain ⟨p,a,rfl,hp,ha,pendingPoints⟩ := answer
    have accepted : Lite.head data ev = some (p.deref.val.map RustPackDot.value,RustPackDot.value a) := by
      simpa only [alloc.vec.Vec.deref,Slice.from_val,hp,ha] using head
    have go : (circuit m).verify_links ctx t = ok (.Ok (p,a),v) := by
      change mapResult id (NamedRustLinks.run m ctx t) = _
      simp [mapResult,run]
    rw [step_good go]
    dsimp only
    have limits := Lite.pointBounds (bounds c.supported) hbl hh hn accepted
    have count := Lite.point_count data hn
    obtain ⟨⟨rules,w⟩,proof,next,result⟩ := TapeBufferReader.found
      (RustPackPoints.run points ctx v p.deref a ng bl h raw c.last
        data.values (data.ring.map Event.challenge) gn gbl gh limits count pendingPoints)
    rw [Lite.pointOutput hbl hh accepted,Lite.pointDecision accepted] at result
    cases final : Lite.decision data ev with
    | none =>
      rw [final] at result
      have eq : rules = .Err 1#u8 := result
      subst rules
      have fail : ops.packing.verify_points (circuit m) v ctx p.deref a = ok (.Err 1#u8,w) := by
        change mapResult mapClaims (RustPackPoints.verify_points points v ctx p.deref a) = _
        unfold mapResult
        rw [proof,bind_ok]
        rfl
      rw [step_bad fail,spec_ok]
      exact rejectLink final
    | some claims =>
      rw [final] at result
      obtain ⟨entries,rfl,view⟩ := (show ∃ entries, rules = .Ok entries ∧
        entries.val.map RustPackPoints.view = claims from result)
      have exact : ops.packing.verify_points (circuit m) v ctx p.deref a =
          ok (.Ok (mapClaims entries),w) := by
        change mapResult mapClaims (RustPackPoints.verify_points points v ctx p.deref a) = _
        unfold mapResult
        rw [proof,bind_ok]
        rfl
      have linked : (Prefix.links geometryOf c.plans).run (tail ++ es) =
          some (claimsView (mapClaims entries).val,data.ring.map Event.challenge ++ es) := by
        rw [ref,final,claimVector,view]
        rfl
      obtain ⟨all,first,weight,txn,alpha,out,target,push,ring,sample,batch,finished⟩ :=
        finish (circuit m) g c hm hl compressed packed linked (dims (bounds c.supported) linked) data.nring next
      rw [step_good exact,push,bind_ok,ring,bind_ok]
      simp only [uncurry_apply_pair]
      rw [sample,bind_ok]
      simp only [uncurry_apply_pair]
      rw [batch,bind_ok,spec_ok]
      exact finished

end
end NamedRoster.Reduction
