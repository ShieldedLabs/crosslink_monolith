module
public import ReaderNonceSteps

/-! Native callback exit states. Rejection preserves the mutations already made. -/
@[expose] public section
namespace Compact.Portable.ReaderNonce
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol TapeBuffer RustNonce
set_option maxHeartbeats 600000

theorem scalar_short (t u : T) (next : transcript.Transcript.next t = ok (.Err .ProofExhausted,u)) :
    transcript.Transcript.next_scalar t = ok (.Err .ProofExhausted,u) := by
  simp [transcript.Transcript.next_scalar,next,core.result.Result.Insts.CoreOpsTry.branch,
    core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual,core.convert.FromSame.from]

theorem scalar_full (t u : T) (x : E) (s : S) (next : transcript.Transcript.next t = ok (.Ok x,u))
    (step : transcript.Sponge.observe u.sponge x = ok s) :
    transcript.Transcript.next_scalar t = ok (.Ok x,{u with sponge := s}) := by
  simp [transcript.Transcript.next_scalar,next,core.result.Result.Insts.CoreOpsTry.branch,step]

theorem grind_zero (t : T) :
    transcript.Transcript.grind_check t 0#u32 = ok (.Ok (),t) := by
  simp [transcript.Transcript.grind_check]

theorem grind_short (t u : T) (bits : U32) (nz : bits ≠ 0#u32)
    (next : transcript.Transcript.next t = ok (.Err .ProofExhausted,u)) :
    transcript.Transcript.grind_check t bits = ok (.Err .ProofExhausted,u) := by
  simp [transcript.Transcript.grind_check,nz,next,core.result.Result.Insts.CoreOpsTry.branch,
    core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual,core.convert.FromSame.from]

theorem grind_high (t u : T) (bits : U32) (x : E) (nz : bits ≠ 0#u32)
    (next : transcript.Transcript.next t = ok (.Ok x,u))
    (high : ¬(x.c1 = 0#u64 ∧ x.c2 = 0#u64)) :
    transcript.Transcript.grind_check t bits = ok (.Err .GrindingNonce,u) := by
  by_cases c : x.c1 = 0#u64
  · have d : x.c2 ≠ 0#u64 := fun h => high ⟨c,h⟩
    simp [transcript.Transcript.grind_check,nz,next,core.result.Result.Insts.CoreOpsTry.branch,
      c,d,RustNonce.require,core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual,
      core.convert.FromSame.from]
  · simp [transcript.Transcript.grind_check,nz,next,core.result.Result.Insts.CoreOpsTry.branch,
      c,RustNonce.require,core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual,
      core.convert.FromSame.from]

abbrev Answer := core.result.Result Unit TranscriptVerifierError

def decision (checked : Bool) (pow : U64) (bits : U32) : Answer :=
  if checked then
    if pow.val % 2^min bits.val 64 = 0 then .Ok () else .Err .GrindingNonce
  else .Ok ()

theorem grind_low (t u : T) (bits : U32) (x : E) (nz : bits ≠ 0#u32)
    (next : transcript.Transcript.next t = ok (.Ok x,u))
    (narrow : x.c1 = 0#u64 ∧ x.c2 = 0#u64) (pow : U64) (s : S)
    (step : transcript.Sponge.absorb_nonce u.sponge x = ok (pow,s)) :
    transcript.Transcript.grind_check t bits = ok (decision u.checked pow bits,{u with sponge := s}) := by
  obtain ⟨m,eq,v⟩ := found (mask_exact bits)
  simp [mask,RustNonce.core.num.U64.checked_shl] at eq
  have iff := low_bits pow m _ v
  simp [transcript.Transcript.grind_check,nz,next,core.result.Result.Insts.CoreOpsTry.branch,
    narrow.1,narrow.2,step,RustNonce.require,RustNonce.core.num.U64.checked_shl,eq,lift,iff,
    decision,core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual,
    core.convert.FromSame.from]
  split
  · split <;> simp
  · rfl


/-- A successful 24-byte read appends exactly one entry to the native log.
    The external allocator must be available at runtime. -/
def Space (t : T) := t.read.scalars.val.length < Usize.max

/-- Both replay and checked modes use the same transcript transition.
    Failure on the two high limbs occurs before the tagged absorption.
    Failure of the checked mask occurs after setting the one-use cache.
    The final sample equality describes that cache even on rejection.
    It does not run a verifier continuation after an error. -/
def GrindExit (t : T) (bits : U32) (out : Answer × T) : Prop :=
  let p := bytes t.proof
  if bits = 0#u32 then out = (.Ok (),t)
  else
    (∃ rest, RustRoster.tape_scalar t.proof = ok (none,rest) ∧
      p.length < 24 ∧ bytes rest = p.drop (TapeScalar.shortUsed p.length) ∧
      out = (.Err .ProofExhausted,{t with proof := rest})) ∨
    (∃ (x : TapeDigest.Triple) (rest : Slice U8) (v : alloc.vec.Vec E),
      RustRoster.tape_scalar t.proof = ok (some x,rest) ∧
      24 ≤ p.length ∧ TapeDigest.triple x = TapeScalar.limbs p ∧ bytes rest = p.drop 24 ∧
      v.val = t.read.scalars.val ++ [fieldOf x] ∧
      let u := record t rest v
      if x.2.1.val = 0 ∧ x.2.2.val = 0 then
        ∃ a b r,
          RustRoster.tape_absorb portable t.sponge.state (TapeBufferReader.encode x 4) = ok a ∧
          RustRoster.tape_squeeze portable a = ok (r,b) ∧
          let raw := rootBytes r
          out = (decision t.checked (RustNonce.word (raw.drop 24)) bits,
            withSponge u b (some (mixed raw))) ∧
          transcript.Transcript.sample out.2 = ok (mixed raw,withSponge u b none)
      else out = (.Err .GrindingNonce,u))

theorem grind_exact (t : T) (s : Sponge) (rep : Represents t.sponge.state s)
    (fresh : t.sponge.ground = none) (room : Space t) (bits : U32) :
    transcript.Transcript.grind_check t bits ⦃ out => GrindExit t bits out ⦄ := by
  by_cases nz : bits = 0#u32
  · subst bits
    rw [grind_zero,spec_ok]
    simp [GrindExit]
  obtain ⟨⟨o,rest⟩,read,model⟩ := found (TapeScalar.exact_read t.proof)
  cases o with
  | none =>
    rw [grind_short _ _ _ nz (next_short _ _ read),spec_ok]
    simp only [GrindExit,nz,ite_false]
    split at model
    · simp [TapeScalar.decode] at model
    · exact .inl ⟨rest,read,by omega,congrArg Prod.snd model,rfl⟩
  | some x =>
    have shape : 24 ≤ (bytes t.proof).length ∧
        TapeDigest.triple x = TapeScalar.limbs (bytes t.proof) ∧
        bytes rest = (bytes t.proof).drop 24 := by
      split at model
      · exact ⟨by assumption,Option.some.inj (congrArg Prod.fst model.1),
          congrArg Prod.snd model.1⟩
      · simp [TapeScalar.decode] at model
    obtain ⟨v,push,entries⟩ := found (alloc.vec.Vec.push_spec t.read.scalars (fieldOf x) room)
    have advance := next_full _ _ _ _ read push
    by_cases narrow : x.2.1.val = 0 ∧ x.2.2.val = 0
    · obtain ⟨a,step,_,ready⟩ := found (observe_portable _ _ rep _ x 4 (.inr rfl)
        (TapeBufferReader.encode_exact _ _))
      obtain ⟨⟨r,b⟩,sq,_⟩ := found (squeeze_portable _ _ ready)
      have test := grind_low _ _ _ _ nz advance
        ⟨(zero_iff _).mpr narrow.1,(zero_iff _).mpr narrow.2⟩ _ _
        (observe_nonce t.sponge (fieldOf x) a b r fresh step sq)
      rw [test,spec_ok]
      simp only [GrindExit,nz,ite_false]
      refine .inr ⟨x,rest,v,read,shape.1,shape.2.1,shape.2.2,entries,?_⟩
      rw [ite_eq_left narrow]
      exact ⟨a,b,r,step,sq,rfl,
        sample_cached (withSponge (record t rest v) b (some (mixed (rootBytes r)))) _ rfl⟩
    · have bad : ¬((fieldOf x).c1 = 0#u64 ∧ (fieldOf x).c2 = 0#u64) := by
        rw [zero_iff,zero_iff]; exact narrow
      rw [grind_high _ _ _ _ nz advance bad,spec_ok]
      simp only [GrindExit,nz,ite_false]
      refine .inr ⟨x,rest,v,read,shape.1,shape.2.1,shape.2.2,entries,?_⟩
      rw [ite_eq_right narrow]

theorem unchecked (pow : U64) (bits : U32) : decision false pow bits = .Ok () := rfl

theorem checked_full (pow : U64) (bits : U32) (h : 64 ≤ bits.val) :
    decision true pow bits =
      if pow = 0#u64 then .Ok () else .Err .GrindingNonce := by
  simp [decision,min_eq_right h,zero_iff]

end Compact.Portable.ReaderNonce
