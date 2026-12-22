module
public import ReaderNonceGrind

/-! Composition with the independent physical tape. The observation history is ghost state. -/
@[expose] public section
namespace Compact.Portable.ReaderNonce
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol TapeBuffer RustNonce PhysicalTape
set_option maxHeartbeats 750000


theorem sample_agrees (t : T) (s : Sponge) (rep : Represents t.sponge.state s)
    (back : Slice U8) (es : List Event) :
    transcript.Transcript.sample t ⦃ out =>
      let x := scalar out.1
      execute PhysicalTape.sample (physical t back es) =
        ok (some (x,physical out.2 back (.challenge x :: es))) ⦄ := by
  cases h : t.sponge.ground with
  | some e =>
    rw [sample_cached t e h,spec_ok,PhysicalTape.sample,exec_primitive]
    simp [physical,h,withSponge]
  | none =>
    obtain ⟨⟨r,b⟩,eq,_⟩ := found (squeeze_portable _ _ rep)
    rw [sample_fresh t h r b eq,spec_ok,PhysicalTape.sample,exec_primitive]
    simp [physical,h,eq,←mixed_exact,withSponge]

def valueView (out : core.result.Result E TranscriptVerifierError × T) (back : Slice U8) (es : List Event) :
    Option (Unit × State) :=
  match out.1 with
  | .Err _ => none
  | .Ok x => some ((),physical out.2 back (.value (scalar x) :: es))

theorem value_agrees (t : T) (s : Sponge) (rep : Represents t.sponge.state s)
    (fresh : t.sponge.ground = none) (room : Space t) (back : Slice U8) (es : List Event) :
    transcript.Transcript.next_scalar t ⦃ out =>
      execute PhysicalTape.value (physical t back es) = ok (valueView out back es) ⦄ := by
  obtain ⟨⟨o,rest⟩,read,_⟩ := found (TapeScalar.scalar t.proof)
  cases o with
  | none =>
    rw [scalar_short _ _ (next_short _ _ read),spec_ok,PhysicalTape.value,exec_primitive]
    simp [valueView,physical,TapeBufferReader.value,read]
  | some x =>
    obtain ⟨v,push,_⟩ := found (alloc.vec.Vec.push_spec t.read.scalars (fieldOf x) room)
    obtain ⟨b,step,_⟩ := found (observe_portable _ _ rep _ x 1 (.inl rfl)
      (TapeBufferReader.encode_exact _ _))
    rw [scalar_full _ _ _ _ (next_full _ _ _ _ read push)
      (observe t.sponge (fieldOf x) b fresh step),spec_ok,PhysicalTape.value,exec_primitive]
    simp [valueView,physical,TapeBufferReader.value,read,step,record,fresh]
    rfl

def nonceView (t : T) (out : Answer × T) (back : Slice U8) (es : List Event) :
    Option (Unit × State) :=
  match out.1 with
  | .Err _ => none
  | .Ok _ => some ((),physical out.2 back (.nonce (low 8 (bytes t.proof)) :: es))

theorem nonce_agrees (t : T) (s : Sponge) (rep : Represents t.sponge.state s)
    (fresh : t.sponge.ground = none) (room : Space t) (checked : t.checked = true)
    (back : Slice U8) (es : List Event) :
    transcript.Transcript.grind_check t 17#u32 ⦃ out =>
      execute PhysicalChecks.nonce (physical t back es) = ok (nonceView t out back es) ⦄ := by
  have nz : 17#u32 ≠ 0#u32 := by decide
  have clear : (physical t back es).ground.isNone = true := by simp [physical,fresh]
  apply spec_mono (grind_exact t s rep fresh room _)
  intro out exit
  rw [PhysicalChecks.nonce,PhysicalTape.fresh,exec_primitive,ite_eq_left clear,exec_primitive]
  simp only [GrindExit,nz,ite_false] at exit
  rcases exit with ⟨rest,read,_,_,rfl⟩ | ⟨x,rest,v,read,_,shape,_,_,exit⟩
  · simp [nonceView,physical,read]
  · have first : x.1.val = low 8 (bytes t.proof) :=
      congrArg (fun a : TapeScalar.Limbs => a.1) shape
    split at exit
    · rename_i narrow
      obtain ⟨a,b,r,step,sq,rfl,_⟩ := exit
      simp [physical,read,step,sq,TapeDigest.triple,narrow.1,narrow.2,first,
        ← mixed_exact,decision,checked]
      split <;> simp [nonceView,physical,record,withSponge]
    · rename_i wide
      rw [exit]
      simp [physical,read,nonceView,TapeDigest.triple,wide]

theorem checked17_reference (t : T) (s : Sponge) (rep : Represents t.sponge.state s)
    (fresh : t.sponge.ground = none) (room : Space t) (checked : t.checked = true)
    (back : Slice U8) (es : List Event) :
    transcript.Transcript.grind_check t 17#u32 ⦃ out =>
      Related (nonceView t out back es) (grind.run (view (physical t back es) s)) ⦄ := by
  apply spec_mono (nonce_agrees t s rep fresh room checked back es)
  intro out h
  have sim := PhysicalChecks.nonce_exact (physical t back es) s rep (by simp [physical,fresh])
  rw [h,spec_ok] at sim
  exact sim

theorem sample_reference (t : T) (s : Sponge) (rep : Represents t.sponge.state s)
    (back : Slice U8) (es : List Event) :
    transcript.Transcript.sample t ⦃ out =>
      let x := scalar out.1
      Related (some (x,physical out.2 back (.challenge x :: es)))
        (challenge.run (view (physical t back es) s)) ⦄ := by
  apply spec_mono (sample_agrees t s rep back es)
  intro out h
  have sim := PhysicalTape.sample_exact (physical t back es) s rep
  rw [h,spec_ok] at sim
  exact sim

theorem value_reference (t : T) (s : Sponge) (rep : Represents t.sponge.state s)
    (fresh : t.sponge.ground = none) (room : Space t) (back : Slice U8) (es : List Event) :
    transcript.Transcript.next_scalar t ⦃ out =>
      Related (valueView out back es) (readScalar.run (view (physical t back es) s)) ⦄ := by
  apply spec_mono (value_agrees t s rep fresh room back es)
  intro out h
  have sim := PhysicalTape.value_exact (physical t back es) s rep
  rw [h,spec_ok] at sim
  exact sim

end Compact.Portable.ReaderNonce
