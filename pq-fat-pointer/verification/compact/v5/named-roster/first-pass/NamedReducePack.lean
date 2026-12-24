module
import all Legacy.TapeBufferReader
public import NamedReduceGkr

@[expose] public section
namespace NamedRoster.Reduction
open Aeneas Aeneas.Std Result WP FlatSpec HistoricalProtocol ScalarBridge
open HistoricalCompact.Portable HistoricalCompact.Portable.NativeInitial
open HistoricalCompact.Portable.NativeExit.Layout RustReduceStack
noncomputable section
set_option maxHeartbeats 2600000
set_option maxRecDepth 3200

variable {ctx : RustInstance.Instance} {raw seed root : Bytes} {earlier es : List Event}
local notation "sizeOf" => ctx.paths.val.length
local notation "geometryOf" => shape ctx.paths.val.length

def packing : RustPackTape.ops.HashLayout RustInstance.Instance :=
  ⟨getters.high_log,getters.block_log,getters.groups⟩

theorem packStages (cpu : RustGkrControl.Machine.Backend) (m : RustEval.Window.Machine)
    (c : Case ctx raw seed root earlier)
    (g : ops.StackShape) {middle d : Cursor} {pre suffix : List Event} {q : RustGkrTape.Data}
    (o : RustGkrControl.ops.BlakeOpening) (u : rc)
    (cut : RustGkrTape.Cut geometryOf middle c.last d pre q suffix)
    (live : Live (raw) u d)
    (compressed : (Algebra.compression (Algebra.tables)
        geometryOf (561 * sizeOf)).run (c.rest ++ es) =
      some ((o.point.val.map scalar,o.slices.val.map scalar),suffix ++ es))
    (finish : ∀ endCursor p tail point slices t,
      PackTape.Cut geometryOf d c.last endCursor suffix p tail →
      Pending raw c.last t tail →
      (Algebra.pack geometryOf (o.point.val.map scalar) (o.slices.val.map scalar)).run
        (suffix ++ es) = some ((pointView point,pointView slices),tail ++ es) →
      spec (@afterPack _ (callbacks cpu) (circuit m) ctx g c.digest (WhirFlow.vector c.z)
        (WhirFlow.element c.x) point slices t)
        (fun out => output c es (toExit out))) :
    spec (@afterGkr (callbacks cpu) _ (circuit m) ctx g c.digest (WhirFlow.vector c.z)
      (WhirFlow.element c.x) (shortOpening o) u)
      (fun out => output c es (toExit out)) := by
  let _ : Callbacks := callbacks cpu
  obtain ⟨_,_,_,block,groups,depth,_,_,_,hb,hg,hh,_,_,ab,ag,ah,_,_⟩ := getters_exact ctx c.supported
  obtain ⟨endCursor,p,tail,parts,_⟩ := PackTape.prepare cut live
  have pending : Pending raw c.last u (p.events ++ tail) :=
    ⟨d,live,fun roots => (parts.reached roots).append (parts.continues roots)⟩
  have widths := compression_length compressed
  have n : (packedOpening (shortOpening o)).point.val.length =
      8 + (geometryOf).logCalls := by
    simpa only [packedOpening,shortOpening,mapVec,alloc.vec.Vec.from_val,List.length_map] using widths.1
  have size := geometry (bounds (c.supported)) n ag ab ah
  have small : 6 + block.val + depth.val ≤ Usize.max := by
    have wide := (bounds (c.supported)).width
    have upper := (bounds (c.supported)).mu.2
    have usize : 30 ≤ Usize.max := by scalar_tac
    omega
  obtain ⟨⟨reply,v⟩,run,ans⟩ := TapeBufferReader.found
    (RustPackTape.run packing ctx geometryOf (packedOpening (shortOpening o))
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
      change mapResult _ (RustPackTape.verify packing u ctx (packedOpening (shortOpening o))) = _
      simp [mapResult,run]
    rw [step_good assigned]
    refine finish endCursor p tail _ _ v parts next ?_
    rw [ordered,reference,ite_eq_left pass,elementVector,elementVector,values]
  case isFalse fail =>
    subst reply
    have rejected :
        ops.packing.verify (circuit m) u ctx (shortOpening o) = ok (.Err 1#u8,v) := by
      change mapResult _ (RustPackTape.verify packing u ctx (packedOpening (shortOpening o))) = _
      simp [mapResult,run]
    rw [step_bad rejected,spec_ok]
    apply reject c
    unfold remaining body
    rw [StateT.run_bind,compressed,ordered]
    simp only [Option.bind_eq_bind,Option.bind,StateT.run_bind,reference,ite_eq_right fail]

end
end NamedRoster.Reduction
