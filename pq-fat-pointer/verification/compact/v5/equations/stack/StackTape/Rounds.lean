module
import all TapeBufferReader
public import StackTape.Selector

/-! At each iteration both controllers use the very same reduction
    state, coefficients and challenge. A failed check leaves the same
    unread rounds at the physical and typed transcript boundaries. -/
@[expose] public section
namespace RustStackTape
open Aeneas Aeneas.Std Result WP FlatSpec FlatProtocol
open Compact.Portable Compact.Portable.NativeInitial
open RustStackIntro (Message refEvent)
set_option maxHeartbeats 1900000
set_option maxRecDepth 2500

variable {raw : Bytes} {last : Cursor} {t : ReaderNonce.T}
    {verdict : TypedResult} {unread : RustStackIntro.ops.Transcript}

structure Coupled (raw : Bytes) (last : Cursor) (verdict : TypedResult)
    (unread : RustStackIntro.ops.Transcript) (result : TapeResult) (u : ReaderNonce.T) : Prop where
  same : Same verdict result
  post : ∃ left : List Message, unread = left.flatMap Message.events ∧
    Pending raw last u (left.flatMap refEvent)

theorem rounds (ms : List Message) (s : ops.Reduction) (n : Usize)
    (pending : Pending raw last t (ms.flatMap refEvent))
    (count : ms.length = n.val)
    (run : RustStackIntro.read_sumcheck_loop1 (ms.flatMap Message.events) s n =
      ok (verdict,unread)) :
    read_sumcheck_loop1 t s n ⦃ out => Coupled raw last verdict unread out.1 out.2 ⦄ := by
  induction ms generalizing t s n with
  | nil =>
    have zero : n = 0#usize := UScalar.eq_of_val_eq count.symm
    subst n
    rw [RustStackIntro.read_sumcheck_loop1.eq_def] at run
    simp at run
    obtain ⟨rfl,rfl⟩ := run
    rw [read_sumcheck_loop1.eq_def]
    simp only [bne_self_eq_false,Bool.false_eq_true,ite_false,spec_ok]
    exact ⟨.accepted s,[],rfl,pending⟩
  | cons m ms ih =>
    have nz : n ≠ 0#usize := by scalar_tac
    have test : (n != 0#usize) = true := by simp [nz]
    obtain ⟨t₁,c₁,h₁⟩ := read pending
    obtain ⟨t₂,c₂,h₂⟩ := read h₁
    obtain ⟨t₃,c₃,h₃⟩ := read h₂
    obtain ⟨t₄,c₄,h₄⟩ := drawn h₃
    rw [RustStackIntro.read_sumcheck_loop1.eq_def] at run
    simp only [test,ite_true,Message.events,List.flatMap_cons,List.cons_append,List.nil_append,
      RustStackIntro.ops.Transcript.next_scalar,RustStackIntro.ops.Transcript.sample,
      RustGkrLayer.ops.Transcript.next_scalar,RustGkrLayer.ops.Transcript.sample,
      bind_ok,RustStackIntro.converted,uncurry_apply_pair,
      core.result.Result.Insts.CoreOpsTry.branch] at run
    rw [read_sumcheck_loop1.eq_def]
    simp only [test,ite_true,c₁,c₂,c₃,c₄,bind_ok,uncurry_apply_pair,converted,
      core.result.Result.Insts.CoreOpsTry.branch]
    obtain ⟨⟨answer,next⟩,step,post⟩ := passed run
    unfold RustStackIntro.ops.Reduction.round at step
    rw [ops.Reduction.round,step,bind_ok]
    cases answer with
    | Ok accepted =>
      cases accepted
      obtain ⟨m',down,hval,_⟩ := TapeBufferReader.found
        (Usize.sub_spec (x := n) (y := 1#usize) (by scalar_tac))
      have len : ms.length = m'.val := by scalar_tac
      simp only [uncurry_apply_pair,bind_ok,down] at post ⊢
      exact ih next m' h₄ len post
    | Err e =>
      simp only [uncurry_apply_pair,bind_tc_ok,bind_ok,
        core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual,
        SumcheckError.Insts.CoreConvertFromRoundError.from,
        RustStackIntro.SumcheckError.Insts.CoreConvertFromRoundError.from] at post ⊢
      obtain ⟨rfl,rfl⟩ := Prod.mk.inj (Result.ok_injective post)
      exact (spec_ok _).mpr ⟨.rejected e,ms,rfl,h₄⟩

end RustStackTape
