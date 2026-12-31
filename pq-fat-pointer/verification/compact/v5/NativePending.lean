module
import all TapeBufferReader
import all TapeOod
public import NativeBody
public import WhirBulk

/-! The frontier before the first WHIR opening has no path bytes and no
    stored openings. The residual event stream fixes every subsequent
    scalar or challenge. No caller-provided event oracle is executed. -/
@[expose] public section
namespace Compact.Portable.NativeInitial
open Aeneas Aeneas.Std Result WP RustPilot FlatSpec FlatProtocol
open ReaderNonce ReaderTranscript ReadStore RustNonce
set_option maxHeartbeats 1300000
set_option maxRecDepth 2000

structure Live (raw : Bytes) (t : T) (c : Cursor) : Prop where
  active : WhirFlow.Active raw t c
  counter : t.path_bytes.val = 0
  paths : (view t.read).openings = []

def Pending (raw : Bytes) (last : Cursor) (t : T) (rest : List Event) : Prop :=
  ∃ c, Live raw t c ∧ ∀ roots, WhirFlow.Flow roots c rest last

variable {raw root : Bytes} {c b last : Cursor} {t u : T} {es : List Event} {x : Scalar}

theorem Live.move (h : Live raw t c) (next : FrontReader.State u b)
    (same : FrontReader.Kept t u) (move : Move c b) : Live raw u b := by
  refine ⟨h.active.move next same move,?_,?_⟩
  · rw [same.counter,h.counter]
  · simpa only [view,same.openings] using h.paths

theorem Pending.done (h : Pending raw last t []) : Live raw t last := by
  obtain ⟨c,a,flows⟩ := h
  cases flows (fun _ => [])
  exact a

theorem Pending.digest (h : Pending raw last t (.digest root :: es)) :
    ∃ r u, transcript.Transcript.next_digest t = ok (.Ok r,u) ∧
      rootBytes r = root ∧ Pending raw last u es := by
  obtain ⟨c,now,flows⟩ := h
  cases flows (fun _ => []) with
  | cons head tail =>
    cases head with
    | digest clean size =>
      obtain ⟨⟨(_|err),u⟩,run,out⟩ := TapeBufferReader.found
        (FrontReader.root t c now.active.state (now.active.ready clean size))
      · obtain ⟨_,eq,state,same⟩ := out
        refine ⟨_,u,run,by simpa only [bytes,rootBytes,Array.val_to_slice] using eq,_,now.move state same (root_one _ _ _ (TapeOod.root_run c size)),?_⟩
        intro roots
        cases flows roots with
        | cons s rest => cases s; exact rest
      · obtain ⟨_,_,short⟩ := out
        omega

theorem Pending.value (h : Pending raw last t (.value x :: es)) :
    ∃ y u, transcript.Transcript.next_scalar t = ok (.Ok y,u) ∧
      scalar y = x ∧ Pending raw last u es := by
  obtain ⟨c,now,flows⟩ := h
  cases flows (fun _ => []) with
  | cons head tail =>
    cases head with
    | value clean size =>
      obtain ⟨⟨(_|err),u⟩,run,out⟩ := TapeBufferReader.found
        (FrontReader.value t c now.active.state (now.active.ready clean size))
      · obtain ⟨_,eq,state,same⟩ := out
        have seen := TapeOod.value_run c size
        rw [TapeOod.one_scalar] at seen
        refine ⟨_,u,run,eq,_,now.move state same (scalar_one _ _ _ seen),?_⟩
        intro roots
        cases flows roots with
        | cons s rest => cases s; exact rest
      · obtain ⟨_,short,_⟩ := out
        omega

theorem Pending.sample (h : Pending raw last t (.challenge x :: es)) :
    ∃ y u, transcript.Transcript.sample t = ok (y,u) ∧
      scalar y = x ∧ Pending raw last u es := by
  obtain ⟨c,now,flows⟩ := h
  cases flows (fun _ => []) with
  | cons head tail =>
    cases head with
    | sample read =>
      obtain ⟨⟨y,u⟩,run,result,state,same⟩ := TapeBufferReader.found
        (FrontReader.sample t c now.active.state)
      have eq := (Prod.mk.inj (Option.some.inj (result.symm.trans read))).1
      refine ⟨y,u,run,eq,_,now.move state same (draw_one _ _ _ result),?_⟩
      intro roots
      cases flows roots with
      | cons s rest => cases s; exact rest

end Compact.Portable.NativeInitial
