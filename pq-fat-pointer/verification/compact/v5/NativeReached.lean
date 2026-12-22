module
import all TapeBufferReader
public import NativeEntry

/-!
The exported verifier enters the equation pass only after a successful
first walk. No premise about first-pass success is imposed on the callers
of either exported API.
-/
@[expose] public section
namespace Compact.Portable.NativeReached
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol FlatContract RustEquations NativeEquations
set_option maxHeartbeats 1300000

/-- The second call must return exactly the first Read on acceptance,
    or an ordinary Rust error on rejection. This is required for every
    admitted input whose first walk returned a complete tape. -/
def Law (s : SecondPass) : Prop :=
  ∀ (i : Input), rosterDigest i.r = i.s.rosterRoot → ∀ ctx, NativeInstance.Matches ctx i →
    ∀ t es, i.events = some es → ReadStore.represents ReadStore.capture (bytes i.tail) t es →
    s.run ctx i.tail ⦃ out =>
      ordinary out = if Compact.equations i.s i.r (bytes i.hints) es then some t else none ⦄

theorem of_total (s : SecondPass) (law : SecondLaw s) : Law s := by
  intro i root ctx matchCtx t es hr repr
  apply spec_mono (law i root ctx matchCtx)
  intro out result
  unfold Input.events at hr
  simp only [TwoPass.solve,TwoPass.input,hr,PathLink.check_eq] at result
  cases b : Compact.equations i.s i.r (bytes i.hints) es with
  | false =>
    simp [b,guard] at result
    cases h : ordinary out with
    | none => rfl
    | some x => simp [h,Reads] at result
  | true =>
    simp [b,guard] at result
    cases h : ordinary out with
    | none => simp [h,Reads] at result
    | some x =>
      rw [h] at result
      obtain ⟨vs,he,seen⟩ := result
      have same : es = vs := Option.some.inj he
      subst vs
      rw [ReadStore.unique ReadStore.capture (bytes i.tail) es _ _ seen repr]
      rfl

theorem contracts (s : SecondPass) (law : Law s) :
    Binding.Contracts (ops s) (ReadStore.represents ReadStore.capture) where
  compare := ReadStore.records
  walk i _ n seed hn hs := by
    have count : (bytes i.hints).length / 80 = i.s.signers.card := by rw [i.count]; omega
    have eq : readFrom n.val (rootBytes seed) (bytes i.tail) = i.events := by
      rw [hs,Standard.contents,i.statement,i.roster,Input.events,readEvents,count,hn]
      rfl
    obtain ⟨es,run,same⟩ := TapeBufferReader.found (NativeSchedule.replay_exact n seed i.tail)
    have first := NativeCaller.walk_checked n seed i.tail
    rw [run,spec_ok,same,eq] at first
    exact first
  build i root := by
    obtain ⟨st,ctx,decoded,constructed,_,matchesCtx⟩ := NativeInstance.build i
    refine ⟨st,ctx,decoded,constructed,?_⟩
    intro t es hr repr
    change solve s ctx i.tail ⦃ _ => _ ⦄
    rw [solve_eq]
    apply spec_bind (law i root ctx matchesCtx t es hr repr)
    intro out success
    rw [spec_ok,success]
    cases Compact.equations i.s i.r (bytes i.hints) es <;> simp

theorem laws (s : SecondPass) (law : Law s) : Laws (kernel s) retained where
  reader i _ n seed hn hs := by
    have count : (bytes i.hints).length / 80 = i.s.signers.card := by rw [i.count]; omega
    have eq : readFrom n.val (rootBytes seed) (bytes i.tail) = i.events := by
      rw [hs,Standard.contents,i.statement,i.roster,Input.events,readEvents,count,hn]
      rfl
    exact eq ▸ read_exact s n seed i.tail
  algebra i root t es hr ht := by
    change NativeEquations.equations s i.st i.rows i.hints t ⦃ _ => _ ⦄
    rw [equations_eq]
    exact (Binding.laws (ops s) (contracts s law)).algebra i root (tape t) es hr ht

theorem standalone (s : SecondPass) (law : Law s) (st packet : Slice U8) :
    NativeEntry.verify s st packet ⦃ result =>
      result = Compact.verify FlatProtocol.cfg ⟨bytes st,bytes packet⟩ ⦄ := by
  rw [NativeEntry.verify_eq]
  exact NativeEntry.fixed ▸ driver (laws s law) 5#usize 1#usize RustEntry.v5.PARAMETERS.to_slice st packet

theorem accepts (s : SecondPass) (law : Law s) (st packet : Slice U8) :
    NativeEntry.verify s st packet ⦃ result =>
      result = true ↔ Accepts candidate FlatProtocol.cfg ⟨bytes st,bytes packet⟩ ⦄ := by
  apply spec_mono (standalone s law st packet)
  intro result he
  rw [he,verify_iff Honest.emit]
  rfl

theorem delivered (s : SecondPass) (law : Law s) (expected : Slice U8) (pin : Bool)
    (st packet : Slice U8) :
    NativeEntry.verifyFor s expected pin st packet ⦃ result =>
      result = true ↔ CallerCheck.Intended (bytes expected) pin FlatProtocol.cfg
        ⟨bytes st,bytes packet⟩ ⦄ := by
  rw [NativeEntry.verify_for_eq]
  exact NativeEntry.fixed ▸ CallerCheck.verify_for (laws s law)
    5#usize 1#usize RustEntry.v5.PARAMETERS.to_slice expected pin st packet

end Compact.Portable.NativeReached
