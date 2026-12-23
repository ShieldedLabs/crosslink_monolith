module
import all TapeBufferReader
public import Reduce.Gkr
@[expose] public section
namespace RustReduceStack
open Aeneas Aeneas.Std Result WP FlatSpec FlatProtocol ScalarBridge RustPilot
open Compact.Portable Compact.Portable.NativeInitial Compact.Portable.NativeExit.Layout
noncomputable section
set_option maxHeartbeats 2000000
set_option maxRecDepth 2600

def packLayout : RustPackTape.ops.HashLayout RustInstance.Instance :=
  ⟨getters.high_log,getters.block_log,getters.groups⟩

def afterPack {α : Type} [Callbacks] (c : ops.Circuit α) (ctx : α)
    (g : ops.StackShape) (root : Digest) (z : alloc.vec.Vec E) (ood : E)
    (point slices : alloc.vec.Vec E) (t : rc) : Result Reply :=
  step (c.verify_links ctx t) fun (linkPoint,linkValue) t₇ =>
    step (ops.packing.verify_points c t₇ ctx linkPoint.deref linkValue) fun claims t₈ => do
      let all ← claims.push (z,ood)
      let ((ring,weight),u) ← ops.verifier.ring_switch point slices.deref t₈
      let (a,v) ← ops.Transcript.sample u
      let target ← ops.batch_slice
        (reduce_stack.closure.Insts.CoreOpsFunctionFnTupleShared0PairVecEEE c)
        a ring all.deref ()
      ok (.Ok ⟨v,g,root,target,⟨a,weight,all⟩⟩)

theorem afterGkr_eq {α : Type} [Callbacks] (c : ops.Circuit α) (ctx : α)
    {g : ops.StackShape} {root : Digest} {z : alloc.vec.Vec E} {ood : E}
    {o : ops.BlakeOpening} {t : rc} :
    afterGkr c ctx g root z ood o t =
      step (ops.packing.verify c t ctx o) (fun (p,s) u => afterPack c ctx g root z ood p s u) := rfl

theorem wordVector (v : alloc.vec.Vec E) :
    RustPackTape.vectorView (mapVec words v) = v.val.map scalar := by
  simp only [RustPackTape.vectorView,mapVec,alloc.vec.Vec.from_val,List.map_map]
  rfl

theorem elementVector (v : alloc.vec.Vec RustPackTape.ops.E) :
    pointView (mapVec element v) = RustPackTape.vectorView v := by
  simp only [pointView,RustPackTape.vectorView,mapVec,alloc.vec.Vec.from_val,List.map_map]
  rfl

variable {i : Input} {ctx : RustInstance.Instance} {root : Bytes}
    {earlier es rest : List Event} {b last : Cursor} {digest : Root}
    {z : alloc.vec.Vec ReaderNonce.E} {x : ReaderNonce.E}

theorem packStages (cpu : RustGkrControl.Machine.Backend) (m : RustEval.Window.Machine)
    (formed : NativeInstance.Matches ctx i)
    (seen : Observed i.s.signers.card (rootBytes ctx.seed) (bytes i.tail) root earlier digest z x b last rest)
    (g : ops.StackShape) {middle d : Cursor} {pre suffix : List Event} {q : RustGkrTape.Data}
    (o : RustGkrControl.ops.BlakeOpening) (u : rc)
    (cut : RustGkrTape.Cut (shape i.s.signers.card) middle last d pre q suffix)
    (live : Live (bytes i.tail) u d)
    (compressed : (Algebra.compression (PathLink.tables (PathVector.view ctx.paths))
        (shape i.s.signers.card) (561 * i.s.signers.card)).run (rest ++ es) =
      some ((o.point.val.map scalar,o.slices.val.map scalar),suffix ++ es))
    (finish : ∀ endCursor p tail point slices t,
      PackTape.Cut (shape i.s.signers.card) d last endCursor suffix p tail →
      Pending (bytes i.tail) last t tail →
      (Algebra.pack (shape i.s.signers.card) (o.point.val.map scalar) (o.slices.val.map scalar)).run
        (suffix ++ es) = some ((pointView point,pointView slices),tail ++ es) →
      spec (@afterPack _ (callbacks cpu) (circuit m) ctx g digest (WhirFlow.vector z)
        (WhirFlow.element x) point slices t)
        (fun out => NativeExit.Reduction i ctx root earlier es (toExit out))) :
    spec (@afterGkr (callbacks cpu) _ (circuit m) ctx g digest (WhirFlow.vector z)
      (WhirFlow.element x) (shortOpening o) u)
      (fun out => NativeExit.Reduction i ctx root earlier es (toExit out)) := by
  let _ : Callbacks := callbacks cpu
  obtain ⟨_,_,_,block,groups,depth,_,_,_,hb,hg,hh,_,_,ab,ag,ah,_,_⟩ := getters_exact formed
  obtain ⟨endCursor,p,tail,parts,_⟩ := PackTape.prepare cut live
  have pending : Pending (bytes i.tail) last u (p.events ++ tail) :=
    ⟨d,live,fun roots => (parts.reached roots).append (parts.continues roots)⟩
  have widths := compression_length compressed
  have n : (packedOpening (shortOpening o)).point.val.length =
      8 + (shape i.s.signers.card).logCalls := by
    simpa only [packedOpening,shortOpening,mapVec,alloc.vec.Vec.from_val,List.length_map] using widths.1
  have size := geometry (bounds (supported i)) n ag ab ah
  have small : 6 + block.val + depth.val ≤ Usize.max := by
    have wide := (bounds (supported i)).width
    have upper := (bounds (supported i)).mu.2
    have usize : 30 ≤ Usize.max := by scalar_tac
    omega
  obtain ⟨⟨reply,v⟩,run,ans⟩ := TapeBufferReader.found
    (RustPackTape.run packLayout ctx (shape i.s.signers.card) (packedOpening (shortOpening o))
      groups block depth ⟨hg,ag⟩ ⟨hb,ab⟩ ⟨hh,ah⟩ size small p pending)
  have reference := RustPackTape.reference p (o.point.val.map scalar)
    (o.slices.val.map scalar) (tail ++ es)
  have viewP : RustPackTape.vectorView (packedOpening (shortOpening o)).point = o.point.val.map scalar :=
    wordVector o.point
  have viewS : RustPackTape.vectorView (packedOpening (shortOpening o)).slices = o.slices.val.map scalar :=
    wordVector o.slices
  rw [afterGkr_eq]
  unfold RustPackTape.Accepted at ans
  rw [viewP,viewS] at ans
  dsimp only at ans
  have ordered : suffix ++ es = p.events ++ (tail ++ es) := by rw [parts.split,List.append_assoc]
  split at ans
  case isTrue pass =>
    obtain ⟨point,slices,rfl,values,next⟩ := ans
    have assigned :
        ops.packing.verify (circuit m) u ctx (shortOpening o) =
          ok (.Ok (mapVec element point,mapVec element slices),v) := by
      change mapResult _ (RustPackTape.verify packLayout u ctx (packedOpening (shortOpening o))) = _
      simp [mapResult,run]
    rw [step_good assigned]
    refine finish endCursor p tail _ _ v parts next ?_
    rw [ordered,reference,if_pos pass,elementVector,elementVector,values]
  case isFalse fail =>
    subst reply
    have rejected :
        ops.packing.verify (circuit m) u ctx (shortOpening o) = ok (.Err 1#u8,v) := by
      change mapResult _ (RustPackTape.verify packLayout u ctx (packedOpening (shortOpening o))) = _
      simp [mapResult,run]
    rw [step_bad rejected,spec_ok]
    apply reject formed seen
    unfold Compact.Portable.NativeExit.Layout.body NativeInitial.remaining
    rw [StateT.run_bind,compressed,ordered]
    simp only [Option.bind_eq_bind,Option.bind,StateT.run_bind,reference,if_neg fail]

end
end RustReduceStack
