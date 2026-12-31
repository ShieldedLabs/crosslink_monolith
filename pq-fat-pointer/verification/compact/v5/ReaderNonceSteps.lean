module
public import ReaderNonceMask
public import PhysicalChecks
public import NativeTapeLink

/-! Exact operational lemmas for the projected verifier callbacks. -/
@[expose] public section
namespace Compact.Portable.ReaderNonce
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol TapeBuffer RustNonce
set_option maxHeartbeats 600000

theorem found {α : Type} {x : Result α} {P : α → Prop}
    (h : spec x P) : ∃ a, x = ok a ∧ P a := by
  cases x using Result.cases with
  | ret a => exact ⟨a,rfl,(spec_ok _).mp h⟩
  | vis => simp at h
  | div => simp at h

def physical (t : T) (back : Slice U8) (events : List Event) : PhysicalTape.State :=
  ⟨⟨t.proof,t.sponge.state,events⟩,back,t.sponge.ground.map scalar⟩

def withSponge (t : T) (b : Buffer) (cache : Option E) : T :=
  { t with sponge := ⟨b,cache⟩ }

def record (t : T) (rest : Slice U8) (v : alloc.vec.Vec E) : T :=
  {t with proof := rest, read := {t.read with scalars := v}}

def fieldOf (x : TapeDigest.Triple) : E := ⟨x.1,x.2.1,x.2.2⟩

private theorem slot_3_0 (a b c : U64) :
    Array.index_usize (Array.make 3#usize [a,b,c]) 0#usize = ok a := rfl

private theorem slot_3_1 (a b c : U64) :
    Array.index_usize (Array.make 3#usize [a,b,c]) 1#usize = ok b := rfl

private theorem slot_3_2 (a b c : U64) :
    Array.index_usize (Array.make 3#usize [a,b,c]) 2#usize = ok c := rfl

private theorem slot_4_0 (a b c d : U64) :
    Array.index_usize (Array.make 4#usize [a,b,c,d]) 0#usize = ok a := rfl

private theorem slot_4_1 (a b c d : U64) :
    Array.index_usize (Array.make 4#usize [a,b,c,d]) 1#usize = ok b := rfl

private theorem slot_4_2 (a b c d : U64) :
    Array.index_usize (Array.make 4#usize [a,b,c,d]) 2#usize = ok c := rfl

private theorem slot_4_3 (a b c d : U64) :
    Array.index_usize (Array.make 4#usize [a,b,c,d]) 3#usize = ok d := rfl

theorem sample_cached (t : T) (e : E) (h : t.sponge.ground = some e) :
    transcript.Transcript.sample t = ok (e,withSponge t t.sponge.state none) := by
  simp [transcript.Transcript.sample,transcript.Sponge.sample,h,core.option.Option.take,
    RustNonce.core.option.Option.unwrap_or_else,withSponge]

theorem sample_fresh (t : T) (h : t.sponge.ground = none) (r : Root) (b : Buffer)
    (squeeze : RustRoster.tape_squeeze portable t.sponge.state = ok (r,b)) :
    transcript.Transcript.sample t = ok (mixed (rootBytes r),withSponge t b none) := by
  simp [transcript.Transcript.sample,transcript.Sponge.sample,h,
    core.option.Option.take,RustNonce.core.option.Option.unwrap_or_else,
    transcript.Sponge.sample.closure.Insts.CoreOpsFunctionFnOnceTupleE.call_once,
    compact.verifier_tape_squeeze,RustRoster.verifier_tape_squeeze,native_step_eq,squeeze,bind_ok,
    compact.verifier_words,words_eq,
    slot_4_0,slot_4_1,slot_4_2,slot_4_3,field.E.new,lift,mixed,withSponge]

theorem observe (s : S) (x : E) (b : Buffer) (fresh : s.ground = none)
    (absorb : RustRoster.tape_absorb portable s.state
        (TapeBufferReader.encode (limbs x) 1) = ok b) :
    transcript.Sponge.observe s x = ok ⟨b,none⟩ := by
  change RustRoster.tape_absorb portable s.state (TapeBufferReader.encode (x.c0,x.c1,x.c2) 1) = ok b at absorb
  simp [transcript.Sponge.observe,fresh,transcript.DS_OBSERVE,compact.verifier_slot,slot_eq,
    compact.verifier_tape_absorb,RustRoster.verifier_tape_absorb,native_step_eq,
    core.option.Option.is_none,limbs,absorb]

theorem observe_nonce (s : S) (x : E) (a b : Buffer) (r : Root) (fresh : s.ground = none)
    (absorb : RustRoster.tape_absorb portable s.state
        (TapeBufferReader.encode (limbs x) 4) = ok a)
    (squeeze : RustRoster.tape_squeeze portable a = ok (r,b)) :
    transcript.Sponge.absorb_nonce s x =
      ok (RustNonce.word ((rootBytes r).drop 24),⟨b,some (mixed (rootBytes r))⟩) := by
  change RustRoster.tape_absorb portable s.state (TapeBufferReader.encode (x.c0,x.c1,x.c2) 4) = ok a at absorb
  simp [transcript.Sponge.absorb_nonce,fresh,transcript.DS_POW_NONCE,
    compact.verifier_slot,slot_eq,compact.verifier_tape_absorb,RustRoster.verifier_tape_absorb,
    native_step_eq,limbs,absorb,
    compact.verifier_tape_squeeze,RustRoster.verifier_tape_squeeze,squeeze,bind_ok,
    compact.verifier_words,words_eq,
    slot_4_0,slot_4_1,slot_4_2,slot_4_3,field.E.new,lift,core.option.Option.is_none,
    Option.isNone_none, massert_True,eq_self]
  rfl

theorem next_short (t : T) (rest : Slice U8)
    (read : RustRoster.tape_scalar t.proof = ok (none,rest)) :
    transcript.Transcript.next t = ok (.Err .ProofExhausted,{t with proof := rest}) := by
  simp [transcript.Transcript.next,compact.tape_scalar,read,bind_ok,
    core.option.Option.ok_or,core.result.Result.Insts.CoreOpsTry.branch,
    core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual,
    core.convert.FromSame.from,field.E.new]

theorem next_full (t : T) (rest : Slice U8) (x : TapeDigest.Triple) (v : alloc.vec.Vec E)
    (read : RustRoster.tape_scalar t.proof = ok (some x,rest))
    (push : t.read.scalars.push (fieldOf x) = ok v) :
    transcript.Transcript.next t = ok (.Ok (fieldOf x),record t rest v) := by
  simp [transcript.Transcript.next,compact.tape_scalar,read,bind_ok,
    core.option.Option.ok_or,core.result.Result.Insts.CoreOpsTry.branch,
    core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual,
    core.convert.FromSame.from,field.E.new]
  change (do
    let scalars ← t.read.scalars.push (fieldOf x)
    ok ((.Ok (fieldOf x) : core.result.Result E TranscriptVerifierError),record t rest scalars)) = _
  simp [push]
end Compact.Portable.ReaderNonce
