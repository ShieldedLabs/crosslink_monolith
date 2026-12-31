module
import all Init.Control.State
import all Init.Control.Option
public import ReaderTranscript

/-!
Native front digest acquisition. The two array iterations append and
absorb exactly the two padded halves in wire order.
-/
@[expose] public section
namespace Compact.Portable.ReaderTranscript
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol TapeBuffer RustNonce ReaderNonce
set_option maxHeartbeats 600000

abbrev Reply (α : Type) := core.result.Result α TranscriptVerifierError × T

def TwoFree (t : T) := t.read.scalars.val.length + 2 ≤ Usize.max

private theorem digest_step (x : TapeDigest.Triple) (xs : List TapeDigest.Triple)
    (s s' : S) (r : transcript.Read) (v : alloc.vec.Vec E)
    (push : r.scalars.push (fieldOf x) = ok v)
    (obs : transcript.Sponge.observe s (fieldOf x) = ok s') :
    transcript.Transcript.next_digest_loop ⟨x::xs⟩ s r =
      transcript.Transcript.next_digest_loop ⟨xs⟩ s' {r with scalars := v} := by
  rcases x with ⟨a,b,c⟩
  simp only [fieldOf] at push obs
  rw [transcript.Transcript.next_digest_loop]
  simp [RustNonce.core.array.iter.IntoIter.Insts.CoreIterTraitsIteratorIterator.next,
    field.E.new,push,obs]

private theorem digest_stop (s : S) (r : transcript.Read) :
    transcript.Transcript.next_digest_loop ⟨[]⟩ s r = ok (s,r) := by
  rw [transcript.Transcript.next_digest_loop]
  simp [RustNonce.core.array.iter.IntoIter.Insts.CoreIterTraitsIteratorIterator.next]

theorem digest_short (t : T) (read : RustRoster.tape_root t.proof = ok none) :
    transcript.Transcript.next_digest t = ok (.Err .ProofExhausted,t) := by
  simp [transcript.Transcript.next_digest,compact.tape_root,read,core.option.Option.ok_or,
    core.result.Result.Insts.CoreOpsTry.branch,
    core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual,
    core.convert.FromSame.from]

theorem digest_full (t : T) (fresh : t.sponge.ground = none) (room : TwoFree t)
    (d : Root) (lo hi : TapeDigest.Triple) (rest : Slice U8)
    (read : RustRoster.tape_root t.proof = ok (some (d,(lo,hi),rest)))
    (a b : Buffer)
    (first : RustRoster.tape_absorb portable t.sponge.state (TapeBufferReader.encode lo 1) = ok a)
    (last : RustRoster.tape_absorb portable a (TapeBufferReader.encode hi 1) = ok b) :
    ∃ v : alloc.vec.Vec E, v.val = t.read.scalars.val ++ [fieldOf lo,fieldOf hi] ∧
      transcript.Transcript.next_digest t =
        ok (.Ok d,withSponge (record t rest v) b none) := by
  unfold TwoFree at room
  obtain ⟨v1,push1,entries1⟩ := found (alloc.vec.Vec.push_spec t.read.scalars (fieldOf lo) (by omega))
  obtain ⟨v2,push2,entries2⟩ := found (alloc.vec.Vec.push_spec v1 (fieldOf hi)
    (by rw [entries1,List.length_append]; simp; omega))
  have obs1 := ReaderNonce.observe t.sponge (fieldOf lo) a fresh first
  have obs2 := ReaderNonce.observe ⟨a,none⟩ (fieldOf hi) b rfl last
  have step1 := digest_step lo [hi] _ _ t.read v1 push1 obs1
  have step2 := digest_step hi [] _ _ { t.read with scalars := v1 } v2 push2 obs2
  refine ⟨v2,by rw [entries2,entries1,List.append_assoc]; rfl,?_⟩
  simp [transcript.Transcript.next_digest,compact.tape_root,read,core.option.Option.ok_or,
    core.result.Result.Insts.CoreOpsTry.branch,
    RustNonce.Array.Insts.CoreIterTraitsCollectIntoIteratorTIntoIter.into_iter,
    step1,step2,digest_stop,withSponge,record]

/-- Successful observations append two exact padded values. A short digest
    leaves both cursors, all logs, the buffer and the cache untouched. -/
def DigestExit (t : T) (c : Cursor) (out : Reply Root) : Prop :=
  match out.1 with
  | .Err e => e = .ProofExhausted ∧ out.2 = t ∧ readRoot.run c = none
  | .Ok d =>
    let next := TapeOod.rootState c
    readRoot.run c = some (bytes d.to_slice,next) ∧ Window out.2 next ∧
    out.2.checked = t.checked ∧ out.2.path_bytes = t.path_bytes ∧
    out.2.read.openings = t.read.openings ∧ out.2.sponge.ground = none ∧
    (Bounded t → Bounded out.2) ∧
    ∃ lo hi, (TapeDigest.triple lo,TapeDigest.triple hi) = TapeDigest.halves (bytes d.to_slice) ∧
      out.2.read.scalars.val = t.read.scalars.val ++ [fieldOf lo,fieldOf hi]

private theorem fail_root (c : Cursor) : (failure : Walk Unit).run c = none := rfl

theorem digest_window (t : T) (c : Cursor) (w : Window t c)
    (ready : TapeSchedule.Ready 32 c) (room : TwoFree t) :
    transcript.Transcript.next_digest t ⦃ out => DigestExit t c out ⦄ := by
  by_cases fits : 32 ≤ c.front.length
  · obtain ⟨out,read,shape⟩ := found (TapeDigest.root t.proof)
    rw [TapeDigest.rootModel,TapeCursor.cutFront,ite_eq_left
      (by rw [w.unread,List.length_append]; omega),w.unread,
      List.take_append_of_le_length fits,List.drop_append_of_le_length fits] at shape
    rcases out with _ | ⟨d,⟨lo,hi⟩,rest⟩
    · contradiction
    simp only [Option.map_some,Option.some.injEq,TapeDigest.rootBytes,Prod.mk.injEq] at shape
    obtain ⟨digest,pair,tail⟩ := shape
    obtain ⟨a,first,_,valid⟩ := found
      (observe_portable _ _ w.ready _ lo 1 (.inl rfl) (TapeBufferReader.encode_exact _ _))
    obtain ⟨b,last,_,done⟩ := found
      (observe_portable _ _ valid _ hi 1 (.inl rfl) (TapeBufferReader.encode_exact _ _))
    obtain ⟨v,entries,result⟩ := digest_full t (w.clear (ready.weaken (by decide))) room
      d lo hi rest read a b first last
    rw [result,spec_ok]
    have slots := TapeDigest.ordered_slots (c.front.take 32) (by simp [fits])
    have left : TapeDigest.triple lo = (TapeDigest.halves (c.front.take 32)).1 :=
      congrArg Prod.fst pair
    have right : TapeDigest.triple hi = (TapeDigest.halves (c.front.take 32)).2 :=
      congrArg Prod.snd pair
    rw [left,right,slots.1,slots.2] at done
    refine ⟨?_,⟨tail,done,?_⟩,rfl,rfl,rfl,rfl,?_,lo,hi,?_,entries⟩
    · simp [readRoot,takeFront,guard,fits,TapeOod.rootState,TapeDigest.padded,digest]
    · exact ready.clean.symm
    · intro bound
      change t.path_bytes.val + (bytes rest).length ≤ Usize.max
      unfold Bounded at bound
      rw [w.unread,List.length_append] at bound
      rw [tail,List.length_append,List.length_drop]
      omega
    · rw [digest]; exact pair
  · have emptyBack := ready.budget.resolve_left fits
    have short : (bytes t.proof).length < 32 := by
      rw [w.unread,emptyBack]; simp; omega
    obtain ⟨out,read,rfl⟩ := found (TapeDigest.short t.proof short).1
    rw [digest_short t read,spec_ok]
    exact ⟨rfl,rfl,by simp [readRoot,takeFront,guard,fits,fail_root]⟩

end Compact.Portable.ReaderTranscript
