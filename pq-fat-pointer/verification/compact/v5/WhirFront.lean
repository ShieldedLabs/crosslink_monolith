module
import all TapeBufferReader
import all TapeOod
public import WhirFlow
public import WhirFoldOrder

/-! Four primitive callbacks of the second pass. For the existing cursor
    and completed suffix, their successful results, log updates and next
    cursor follow from the actual translated Transcript methods. -/
@[expose] public section
namespace Compact.Portable.WhirFlow
open Aeneas Aeneas.Std Result WP RustPilot FlatSpec FlatProtocol RustNonce
open ReaderNonce ReaderTranscript ReadStore
set_option maxHeartbeats 1300000
set_option maxRecDepth 1800

def element (x : ReaderNonce.E) : ScalarBridge.E := ⟨x.c0,x.c1,x.c2⟩

theorem agreement (x : ReaderNonce.E) : ScalarBridge.scalar (element x) = scalar x :=
  WhirFold.pack x.c0 x.c1 x.c2

variable {p : Input} {t : T} {es : List Event} {x : Scalar} {root : Bytes}

theorem digest (h : Progress p t (.digest root :: es)) :
    ∃ r u, transcript.Transcript.next_digest t = ok (.Ok r,u) ∧
      bytes r.to_slice = root ∧ Progress p u es := by
  obtain ⟨c,now,steps⟩ := h
  cases steps with
  | cons head tail =>
    cases head with
    | digest clean size =>
      obtain ⟨⟨(_|err),u⟩,run,out⟩ := TapeBufferReader.found
        (FrontReader.root t c now.state (now.ready clean size))
      · obtain ⟨_,eq,state,same⟩ := out
        exact ⟨_,u,run,eq,_,now.move state same (root_one _ _ _ (TapeOod.root_run c size)),tail⟩
      · obtain ⟨_,_,short⟩ := out
        omega

theorem value (h : Progress p t (.value x :: es)) :
    ∃ y u, transcript.Transcript.next_scalar t = ok (.Ok y,u) ∧
      scalar y = x ∧ Progress p u es := by
  obtain ⟨c,now,steps⟩ := h
  cases steps with
  | cons head tail =>
    cases head with
    | value clean size =>
      obtain ⟨⟨(_|err),u⟩,run,out⟩ := TapeBufferReader.found
        (FrontReader.value t c now.state (now.ready clean size))
      · obtain ⟨_,eq,state,same⟩ := out
        have seen := TapeOod.value_run c size
        rw [TapeOod.one_scalar] at seen
        exact ⟨_,u,run,eq,_,now.move state same (scalar_one _ _ _ seen),tail⟩
      · obtain ⟨_,short,_⟩ := out
        omega

theorem sample (h : Progress p t (.challenge x :: es)) :
    ∃ y u, transcript.Transcript.sample t = ok (y,u) ∧ scalar y = x ∧ Progress p u es := by
  obtain ⟨c,now,steps⟩ := h
  cases steps with
  | cons head tail =>
    cases head with
    | sample read =>
      obtain ⟨⟨y,u⟩,run,result,state,same⟩ := TapeBufferReader.found
        (FrontReader.sample t c now.state)
      have eq := (Prod.mk.inj (Option.some.inj (result.symm.trans read))).1
      exact ⟨y,u,run,eq,_,now.move state same (draw_one _ _ _ result),tail⟩

theorem nonce (h : Progress p t (.nonce x :: es)) :
    ∃ u, transcript.Transcript.grind_check t 17#u32 = ok (.Ok (),u) ∧ Progress p u es := by
  obtain ⟨c,now,steps⟩ := h
  cases steps with
  | @cons _ b _ _ _ head tail =>
    cases head with
    | grind17 clean read _ =>
      have fit : 24 ≤ c.front.length := by
        by_contra short
        have fail : (failure : Walk Unit).run c = none := rfl
        simp [grind,takeFront,guard,short,fail] at read
      obtain ⟨⟨(_|err),u⟩,run,out⟩ := TapeBufferReader.found
        (FrontReader.nonce t c 0 now.state (now.ready clean fit) now.checked)
      · obtain ⟨d,step,state,same,_⟩ := out
        have eq := (Prod.mk.inj (Option.some.inj (read.symm.trans step))).2
        subst d
        exact ⟨u,run,_,now.move state same (nonce_one _ _ _ read),tail⟩
      · change grind.run c = none at out
        rw [read] at out
        contradiction

end Compact.Portable.WhirFlow
