module
import all TapeBufferReader
public import Reduce.Pack
public import LinkPoints
public import LinksProof.Run
@[expose] public section
namespace RustReduceStack
open Aeneas Aeneas.Std Result WP FlatSpec FlatProtocol ScalarBridge RustPilot
open Compact.Portable Compact.Portable.NativeInitial
open Compact.Portable.NativeExit.Layout Compact.Portable.LinkTape
noncomputable section
set_option maxHeartbeats 2900000
set_option maxRecDepth 3000

def mapClaims (entries : alloc.vec.Vec RustPackPoints.Entry) : alloc.vec.Vec Claim :=
  mapVec (fun (q,z) => (mapVec element q,element z)) entries

theorem claimVector (v : alloc.vec.Vec RustPackPoints.Entry) :
    claimsView (mapClaims v).val = v.val.map RustPackPoints.view := by
  simp only [mapClaims,mapVec,alloc.vec.Vec.from_val,claimsView,List.map_map]
  apply List.map_congr_left
  intro item _
  apply Prod.ext
  · change pointView (mapVec element item.1) = _
    exact elementVector item.1
  · rfl

theorem evalView_eq (x : NativeWire.Reply) : RustLinksTape.evalView x = NativeWire.decode x := by
  cases x with
  | Err e => rfl
  | Ok pair =>
    obtain ⟨bias,weights⟩ := pair
    rfl

variable {i : Input} {ctx : RustInstance.Instance} {root : Bytes}
    {earlier es rest : List Event} {b last : Cursor} {digest : Root}
    {z : alloc.vec.Vec ReaderNonce.E} {x : ReaderNonce.E}

theorem linkStages (cpu : RustGkrControl.Machine.Backend) (m : RustEval.Window.Machine)
    (host : m = RustEval.Window.laptopX86 ∨ m = RustEval.Window.laptopApple)
    (formed : NativeInstance.Matches ctx i)
    (seen : Observed i.s.signers.card (rootBytes ctx.seed) (bytes i.tail) root earlier digest z x b last rest)
    (g : ops.StackShape) (hm : g.mu.val = (shape i.s.signers.card).mu)
    (hl : g.n_lanes.val = (shape i.s.signers.card).lanes)
    {start d : Cursor} {pre tail : List Event} {p : PackTape.Data (shape i.s.signers.card)}
    (point slices : alloc.vec.Vec E) (t : rc)
    (cut : PackTape.Cut (shape i.s.signers.card) start last d pre p tail)
    (pending : Pending (bytes i.tail) last t tail)
    {q sr : Algebra.Point}
    (compressed : (Algebra.compression (PathLink.tables (PathVector.view ctx.paths))
        (shape i.s.signers.card) (561 * i.s.signers.card)).run (rest ++ es) =
      some ((q,sr),pre ++ es))
    (packed : (Algebra.pack (shape i.s.signers.card) q sr).run (pre ++ es) =
      some ((pointView point,pointView slices),tail ++ es)) :
    spec (@afterPack _ (callbacks cpu) (circuit m) ctx g digest (WhirFlow.vector z)
        (WhirFlow.element x) point slices t)
        (fun out => NativeExit.Reduction i ctx root earlier es (toExit out)) := by
  let _ : Callbacks := callbacks cpu
  obtain ⟨data,order,next⟩ := LinkTape.prepare cut pending
  have front : Pending (bytes i.tail) last t
      (data.selector.map Event.challenge ++ data.columns.map Event.challenge ++ RustLinksTape.lineEvents data) := by
    simpa only [Data.events,Data.front,RustLinksTape.lineEvents,RustLinksTape.subsequent,List.append_assoc] using next
  obtain ⟨n,random,columns,u,log,_,_,line,entry,law⟩ :=
    RustLinksOuter.checked m host formed data.selector data.columns data.nselector data.ncolumns front
  let tables := PathLink.tables (PathVector.view ctx.paths)
  let ev := tables.links i.s i.r (bytes i.hints) data.selector data.columns (Lite.reversePoint data)
  have callback : ∀ p : Slice ops.F, p.val.map RustPackDot.value = Lite.reversePoint data →
      spec ((RustLinksOuter.checkedCallback m ctx).call_once (RustLinksOuter.embed ctx,random,columns) p)
        (fun out => RustLinksTape.evalView out = ev) := by
    intro p hp
    have plen : p.val.length = (shape i.s.signers.card).logCalls := by
      rw [← List.length_map (f := RustPackDot.value),hp]
      simp [Lite.reversePoint,data.nrounds]
    obtain ⟨out,run,correct⟩ := law p plen
    rw [run,spec_ok,evalView_eq,correct,hp]
  have sz := (bounds (supported i)).callLog
  have usize : 28 ≤ Usize.max := by scalar_tac
  obtain ⟨⟨response,v⟩,run,answer⟩ := TapeBufferReader.found
    (RustLinksTape.controller _ _ u n data log (by omega) line ev callback)
  have call : RustLinksOuter.run m ctx t = ok (response,v) := entry.trans run
  have ref := Lite.link_run tables i.s i.r (bytes i.hints) data es
  rw [← order] at ref
  change (Algebra.link tables (shape i.s.signers.card) i.s i.r (bytes i.hints)).run (tail ++ es) =
    (Lite.decision data ev).map (fun out => (out,data.ring.map Event.challenge ++ es)) at ref
  dsimp only [tables] at ref
  have rejectLink (bad : Lite.decision data ev = none) :
      NativeExit.Reduction i ctx root earlier es (.Err ()) := by
    apply reject formed seen
    unfold Compact.Portable.NativeExit.Layout.body NativeInitial.remaining
    simp only [StateT.run_bind,compressed,packed,Option.bind_eq_bind,Option.bind,ref,bad,Option.map_none]
  unfold afterPack
  unfold RustLinksTape.Valid at answer
  dsimp only at answer
  cases head : Lite.head data ev with
  | none =>
    rw [head] at answer
    obtain ⟨e,rfl⟩ := answer
    have fail : (circuit m).verify_links ctx t = ok (.Err 1#u8,v) := by
      change mapResult id (RustLinksOuter.run m ctx t) = _
      simp [mapResult,call]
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
      change mapResult id (RustLinksOuter.run m ctx t) = _
      simp [mapResult,call]
    rw [step_good go]
    simp only [uncurry_apply_pair]
    obtain ⟨bl,h,ng,gbl,gh,gn,hbl,hh,hn,limits,count⟩ := Lite.pointArgs formed accepted
    obtain ⟨⟨rules,w⟩,proof,next,result⟩ := TapeBufferReader.found
      (RustPackPoints.run Lite.pointLayout ctx v p.deref a ng bl h (bytes i.tail) last
        data.values (data.ring.map Event.challenge) gn gbl gh limits count pendingPoints)
    try dsimp only at result next
    rw [Lite.pointOutput hbl hh accepted,Lite.pointDecision accepted] at result
    cases final : Lite.decision data ev with
    | none =>
      rw [final] at result
      have eq : rules = .Err 1#u8 := result
      subst rules
      have fail : ops.packing.verify_points (circuit m) v ctx p.deref a = ok (.Err 1#u8,w) := by
        change mapResult mapClaims (RustPackPoints.verify_points Lite.pointLayout v ctx p.deref a) = _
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
        change mapResult mapClaims (RustPackPoints.verify_points Lite.pointLayout v ctx p.deref a) = _
        unfold mapResult
        rw [proof,bind_ok]
        rfl
      have linked : (Algebra.link tables (shape i.s.signers.card) i.s i.r (bytes i.hints)).run (tail ++ es) =
          some (claimsView (mapClaims entries).val,data.ring.map Event.challenge ++ es) := by
        rw [ref,final,claimVector,view]
        rfl
      obtain ⟨all,first,weight,txn,alpha,out,target,push,ring,sample,batch,finished⟩ :=
        finish (circuit m) g formed seen hm hl compressed packed linked data.nring next
      rw [step_good exact,push,bind_ok,ring,bind_ok]
      simp only [uncurry_apply_pair]
      rw [sample,bind_ok]
      simp only [uncurry_apply_pair]
      rw [batch,bind_ok,spec_ok]
      exact finished

end
end RustReduceStack
