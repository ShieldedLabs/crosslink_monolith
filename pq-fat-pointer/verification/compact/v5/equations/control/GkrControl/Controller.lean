module
import all TapeBufferReader
public import GkrControl.Opening
/-! The actual projected controller checks the gate before consuming any
    memory challenges. It consumes the complete word layer and all 64
    slices before the final guard. -/
@[expose] public section
namespace RustGkrControl
open Aeneas Aeneas.Std Result WP alloc.vec FlatSpec FlatProtocol
open Compact.Portable Compact.Portable.NativeInitial
open FlatProtocol.Algebra (Tables Point Round fold mul)
open RustGkrTape (Data weight)
open RustReduction (value)
open RustStackTape (word_value)
noncomputable section
set_option maxHeartbeats 3100000
set_option maxRecDepth 2900

abbrev Reply := core.result.Result ops.BlakeOpening ops.VerifierError

def Answer (raw : Bytes) (last : Cursor) (r : RustReduction.Reduction) (q : Data)
    (tables : Tables) (active : Nat) (rho : Scalar) (reply : Reply) (u : ops.Transcript) : Prop :=
  if q.gate (value r.claim) then
    Live raw u last ∧
    if q.terminal tables active rho (r.point.val.map value) then
      ∃ o, reply = .Ok o ∧ Emitted r q o
    else reply = .Err RustNonce.TranscriptVerifierError.Blake3
  else reply = .Err RustNonce.TranscriptVerifierError.Blake3 ∧ Pending raw last u q.after_gate

variable [cb : Callbacks] {raw : Bytes} {last : Cursor} {t : ops.Transcript}
    {tables : Tables} {active : Nat} {rho : Scalar}

theorem checked (r : RustReduction.Reduction) (q : Data) (a : ops.F192)
    (pending : Pending raw last t q.events)
    (go : q.gate (value r.claim) = true →
      value a = weight active (r.point.val.map value) ∧
      Linear r tables rho ∧ r.point.val.length + 8 ≤ Usize.max) :
    verify_scaled t r a ⦃ out => Answer raw last r q tables active rho out.1 out.2 ⦄ := by
  unfold Data.events at pending
  obtain ⟨⟨ans,u⟩,gate,gates,total,eq,hg,claim,h⟩ := TapeBufferReader.found
    (RustGkrTape.layer q.gates r.claim GATE_LOG (by rw [GATE_LOG,q.gate_count]; rfl) pending)
  change ans = _ at eq
  rw [eq] at gate
  obtain ⟨x,_,one,hx,h⟩ := Pending.value h
  obtain ⟨y,_,two,hy,h⟩ := Pending.value h
  obtain ⟨z,w,three,hz,h⟩ := Pending.value h
  have test : core.cmp.PartialEq.ne.trait_default ops.F192.Insts.CoreCmpPartialEqF192
      total (plus (times (RustStackTape.word x) (RustStackTape.word y)) (RustStackTape.word z)) =
      ok (!(q.gate (value r.claim))) := by
    rw [different,claim,plus_value,times_value,word_value,word_value,word_value,hx,hy,hz]
    rfl
  simp only [verify_scaled,verify_outputs,ops.Reduction.claim,ops.read_layer,gate,
    core.result.Result.Insts.CoreOpsTry.branch,ops.Transcript.next_scalar,
    one,two,three,bind_ok,uncurry_apply_pair,fixed3,ix0,ix1,ix2,multiply,add,test]
  by_cases good : q.gate (value r.claim) = true
  case neg =>
    simp only [good,Bool.not_false,ite_true,ops.VerifierError.Blake3,bind_ok,uncurry_apply_pair,
      core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual,bind_tc_ok,
      spec_ok,Answer,Bool.false_eq_true,ite_false]
    exact ⟨rfl,h⟩
  obtain ⟨weightEq,law,room⟩ := go good
  unfold Data.after_gate at h
  obtain ⟨xs,_,memory,hm,_,h⟩ := Pending.samples (n := 4#usize) h q.memory_count
  obtain ⟨low,_,four,hlo,h⟩ := Pending.value h
  obtain ⟨high,_,five,hhi,h⟩ := Pending.value h
  obtain ⟨b,u,beta,hb,h⟩ := Pending.sample h
  have mem := (cast_values xs).trans hm
  have bet := (word_value b).trans hb
  obtain ⟨linear,constant,wiring,bias,check⟩ :=
    law.apply q gates (castVec xs) (RustStackTape.word b) hg mem bet
  let startWord := start a constant (RustStackTape.word x) (RustStackTape.word y)
    (RustStackTape.word z) (RustStackTape.word low) (RustStackTape.word high) (RustStackTape.word b)
  have seed : value startWord = q.initial tables active rho (r.point.val.map value) := by
    simp only [startWord,start_value,weightEq,bias,word_value,hx,hy,hz,hlo,hhi,hb]
    rfl
  unfold Data.words_log at h
  obtain ⟨⟨ans,u⟩,word,point,target,eq,hp,goal,h⟩ := TapeBufferReader.found
    (RustGkrTape.layer q.words startWord WORD_LOG (by rw [WORD_LOG,q.word_count]; rfl) h)
  change ans = _ at eq
  rw [eq] at word
  have tail : Pending raw last u (q.slices.map Event.value ++ []) := by simpa only [List.append_nil]
  obtain ⟨ys,v,slices,hs,_,h⟩ := Pending.scalars (n := LANES) tail (by rw [LANES,q.slice_count]; rfl)
  have vals := (cast_values ys).trans hs
  obtain ⟨answer,run,linearEq⟩ := check point (castVec ys) hp vals
  have test2 : core.cmp.PartialEq.ne.trait_default ops.F192.Insts.CoreCmpPartialEqF192
      answer target = ok (!(q.terminal tables active rho (r.point.val.map value))) := by
    rw [different,linearEq,goal,seed,show ∀ a b : Scalar, (a == b) = (b == a) from fun a b => Bool.eq_iff_iff.mpr (by rw [beq_iff_eq,beq_iff_eq]; exact eq_comm)]
    rfl
  unfold startWord start at word
  have noXof : massert (¬ False) = ok () := by simp
  simp only [good,Bool.not_true,Bool.false_eq_true,ite_false,ops.Transcript.samples,memory,
    bind_ok,uncurry_apply_pair,convert_all,four,five,
    fixed2,ops.F192.ZERO,RustReduction.ops.F192.ZERO,noXof,ops.Transcript.sample,beta,single,
    wiring,lo,hi,word,ops.Transcript.next_scalars,slices,run,test2]
  by_cases done : q.terminal tables active rho (r.point.val.map value) = true
  · obtain ⟨o,openEq,fields⟩ := all_fields r q point (castVec ys) (castVec xs)
      (RustStackTape.word low) (RustStackTape.word high) room hp vals mem
      ((word_value low).trans hlo) ((word_value high).trans hhi)
    simp only [done,Bool.not_true,Bool.false_eq_true,ite_false,openEq,
      bind_ok,uncurry_apply_pair,spec_ok,Answer,good,ite_true]
    exact ⟨h.done,o,rfl,fields⟩
  · simp only [done,Bool.not_false,ite_true,ops.VerifierError.Blake3,bind_ok,uncurry_apply_pair,
      core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual,bind_tc_ok,
      spec_ok,Answer,good,Bool.false_eq_true,ite_false]
    exact ⟨h.done,rfl⟩
end
end RustGkrControl
