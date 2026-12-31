module
public import TapeBuffer

/-!
Concrete opening callbacks using the translated three-block buffer and
portable XOF. Observe the terminal state even if decoding a token failed.
-/
@[expose] public section
namespace Compact.Portable.TapeBufferReader
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatProtocol TapeBuffer

set_option maxHeartbeats 650000

/-- The wrapper serializes the observation in Lean. -/
def encode (x : TapeDigest.Triple) (tag : Nat) : Root :=
  let b := TapeDigest.slot (TapeDigest.triple x) ++ littleEndian 8 tag
  Aeneas.Std.Array.from (b.map (fun z => (⟨z.toBitVec⟩ : U8)))
    (by simp [b,TapeDigest.slot,littleEndian_length])

theorem encode_exact (x : TapeDigest.Triple) (tag : Nat) :
    rootBytes (encode x tag) = TapeDigest.slot (TapeDigest.triple x) ++ littleEndian 8 tag := by
  simp [encode,rootBytes,Function.comp_def]

/-- The nonce search starts from a clone carrying a zero, tag-4 nonce.
    This models only the setup, never the search or acceptance test. -/
def nonceProbe (t : Buffer) : Result (Aeneas.Std.Array U8 192#usize × Usize) := do
  let copy ← RustRoster.TapeBuffer.Insts.CoreCloneClone.clone t
  let ready ← RustRoster.tape_absorb portable copy (encode (0#u64,0#u64,0#u64) 4)
  RustRoster.TapeBuffer.snapshot ready

theorem nonce_slot (t : Buffer) (s : Sponge) (rep : Represents t s) :
    nonceProbe t ⦃ out =>
      let i := out.2.val / 2
      let j := (out.2.val % 2) * 32
      0 < out.2.val ∧ i < 3 ∧ j + 32 ≤ 64 ∧
        (((bytes out.1.to_slice).drop (i*64)).take 64 |>.drop j).take 32 =
          List.replicate 24 0 ++ littleEndian 8 4 ⦄ := by
  unfold nonceProbe
  apply spec_bind (clone_exact t)
  intro copy eq
  subst copy
  let x : TapeDigest.Triple := (0#u64,0#u64,0#u64)
  apply spec_bind (observe_portable t s rep _ x 4 (.inr rfl) (encode_exact _ _))
  rintro u ⟨_,valid⟩
  have eq : TapeDigest.slot (TapeDigest.triple x) = List.replicate 24 0 := by decide +kernel
  rw [eq] at valid
  exact last_slot u s rep.valid _ (by simp) 4 valid

structure Reader where
  tail : Slice U8
  buffer : Buffer
  events : List Event

def mirror (r : Reader) (s : Sponge) : TapeOod.Reader := ⟨r.tail,s,r.events⟩
abbrev Reply (α : Type) := core.result.Result α Unit × Reader

def root (r : Reader) : Result (Reply Root) := do
  let out ← RustRoster.tape_root r.tail
  match out with
  | none => ok (.Err (),r)
  | some (digest,(a,b),tail) =>
    let u ← RustRoster.tape_absorb portable r.buffer (encode a 1)
    let v ← RustRoster.tape_absorb portable u (encode b 1)
    ok (.Ok digest, ⟨tail,v,.digest (bytes digest.to_slice) :: r.events⟩)

def value (r : Reader) : Result (Reply Unit) := do
  let (out,tail) ← RustRoster.tape_scalar r.tail
  match out with
  | none => ok (.Err (),{r with tail := tail})
  | some x =>
    let u ← RustRoster.tape_absorb portable r.buffer (encode x 1)
    ok (.Ok (),⟨tail,u,.value (TapeScalar.pack (TapeDigest.triple x)) :: r.events⟩)

def draw (r : Reader) : Result Reader := do
  let (low,u) ← RustRoster.tape_squeeze portable r.buffer
  ok ⟨r.tail,u,.challenge (mix (rootBytes low)).1 :: r.events⟩

def adapter : RustRoster.OodReader Reader Unit where
  root := root
  draw := draw
  value := value

private theorem found {α : Type} {x : Result α} {P : α → Prop}
    (h : spec x P) : ∃ a, x = ok a ∧ P a := by
  cases x using Result.cases with
  | ret a => exact ⟨a,rfl,(spec_ok _).mp h⟩
  | vis => simp at h
  | div => simp at h

def Aligned {α : Type} (a : Result (Reply α)) (b : Result (TapeOod.Reply α)) : Prop :=
  ∃ x r s, a = ok (x,r) ∧ b = ok (x,mirror r s) ∧ Represents r.buffer s

theorem root_aligned (r : Reader) (s : Sponge) (rep : Represents r.buffer s) :
    Aligned (root r) (TapeOod.root (mirror r s)) := by
  obtain ⟨out,eq,_⟩ := found (TapeDigest.root r.tail)
  rcases out with _ | ⟨d,⟨a,b⟩,tail⟩
  · refine ⟨.Err (),r,s,?_,?_,rep⟩ <;> simp [root,TapeOod.root,mirror,eq]
  obtain ⟨u,he,_,valid⟩ := found
    (observe_portable r.buffer s rep _ a 1 (.inl rfl) (encode_exact a 1))
  obtain ⟨v,hf,_,ready⟩ := found
    (observe_portable u _ valid _ b 1 (.inl rfl) (encode_exact b 1))
  refine ⟨.Ok d,⟨tail,v,.digest (bytes d.to_slice) :: r.events⟩,_,?_,?_,ready⟩ <;>
    simp [root,TapeOod.root,mirror,eq,he,hf]

theorem value_aligned (r : Reader) (s : Sponge) (rep : Represents r.buffer s) :
    Aligned (value r) (TapeOod.value (mirror r s)) := by
  obtain ⟨⟨out,tail⟩,eq,_⟩ := found (TapeScalar.scalar r.tail)
  cases out with
  | none =>
    refine ⟨.Err (),{r with tail := tail},s,?_,?_,rep⟩ <;> simp [value,TapeOod.value,mirror,eq]
  | some x =>
    obtain ⟨u,he,_,valid⟩ := found
      (observe_portable r.buffer s rep _ x 1 (.inl rfl) (encode_exact x 1))
    refine ⟨.Ok (),⟨tail,u,.value (TapeScalar.pack (TapeDigest.triple x)) :: r.events⟩,
      _,?_,?_,valid⟩ <;> simp [value,TapeOod.value,mirror,eq,he]

theorem draw_aligned (r : Reader) (s : Sponge) (rep : Represents r.buffer s) :
    ∃ t, draw r = ok t ∧ mirror t (squeeze s).2.2 = TapeOod.sample (mirror r s) ∧
      Represents t.buffer (squeeze s).2.2 := by
  obtain ⟨⟨low,u⟩,eq,correct,ready⟩ := found (squeeze_portable _ _ rep)
  refine ⟨⟨r.tail,u,.challenge (squeeze s).1 :: r.events⟩,?_,rfl,ready⟩
  change mix (rootBytes low) = _ at correct
  simp [draw,eq,correct]

theorem loop_aligned (r : Reader) (s : Sponge) (rep : Represents r.buffer s) (n : Usize) :
    ∃ t z, RustRoster.read_ood_loop adapter r n = ok t ∧
      RustRoster.read_ood_loop TapeOod.adapter (mirror r s) n = ok (mirror t z) ∧
      Represents t.buffer z := by
  rw [RustRoster.read_ood_loop.eq_1 adapter,RustRoster.read_ood_loop.eq_1 TapeOod.adapter]
  split
  · obtain ⟨t,ht,hs,hrep⟩ := draw_aligned r s rep
    have dec : n - 1#usize ⦃ m => m.val = n.val - 1 ⦄ := by step; assumption
    obtain ⟨m,hm,sz⟩ := found dec
    simp only [show adapter.draw = draw by rfl,ht,bind_ok,
      show TapeOod.adapter.draw = fun x => ok (TapeOod.sample x) by rfl,← hs,hm]
    exact loop_aligned t _ hrep m
  · exact ⟨r,s,rfl,rfl,rep⟩
termination_by n.val
decreasing_by scalar_decr_tac

theorem read_aligned (r : Reader) (s : Sponge) (rep : Represents r.buffer s) (n : Usize) :
    Aligned (RustRoster.read_ood adapter r n)
      (RustRoster.read_ood TapeOod.adapter (mirror r s) n) := by
  obtain ⟨x,t,z,hx,ht,ready⟩ := root_aligned r s rep
  unfold RustRoster.read_ood
  simp only [show adapter.root = root by rfl,show TapeOod.adapter.root = TapeOod.root by rfl,
    hx,ht,bind_ok]
  cases x with
  | Err e => exact ⟨.Err e,t,z,rfl,rfl,ready⟩
  | Ok d =>
    obtain ⟨u,v,hu,hv,valid⟩ := loop_aligned t z ready n
    obtain ⟨y,w,b,hy,hw,last⟩ := value_aligned u v valid
    cases y with
    | Ok a =>
      refine ⟨.Ok d,w,b,?_,?_,last⟩
      · simp [show adapter.value = value by rfl,hu,hy]
      · simp [show TapeOod.adapter.value = TapeOod.value by rfl,hv,hw]
    | Err e =>
      refine ⟨.Err e,w,b,?_,?_,last⟩
      · simp [show adapter.value = value by rfl,hu,hy]
      · simp [show TapeOod.adapter.value = TapeOod.value by rfl,hv,hw]

/-- Error propagation includes the actual bytes consumed by a short scalar.
    A rejected token cannot be mistaken for translator failure. -/
theorem exact_read (r : Reader) (s : Sponge) (rep : Represents r.buffer s) (n : Usize) :
    RustRoster.read_ood adapter r n ⦃ out =>
      ∃ z, Represents out.2.buffer z ∧
        TapeOod.answer (out.1,mirror out.2 z) = TapeOod.frontier n.val (mirror r s).view ⦄ := by
  obtain ⟨x,t,z,eq,b,ready⟩ := read_aligned r s rep n
  have h := TapeOod.exact_read (mirror r s) n
  rw [b,spec_ok] at h
  rw [eq,spec_ok]
  exact ⟨z,ready,h⟩

/-- At each scheduled opening the caller supplies the unread window and
    a matching physical buffer. The two cursors and the event history are
    recovered on success. On rejection the remaining buffer is still valid. -/
theorem resume (r : Reader) (s : Sponge) (rep : Represents r.buffer s) (n : Usize)
    (c : Cursor) (ready : TapeSchedule.Ready 56 c)
    (window : (mirror r s).view = TapeOod.joined c) :
    RustRoster.read_ood adapter r n ⦃ out =>
      ∃ z, Represents out.2.buffer z ∧
        (TapeOod.outcome (out.1,mirror out.2 z)).map
          (fun p => (p.1,TapeOod.separate (c.front.length - 56) p.2)) =
        (TapeOod.opening n.val).run c ⦄ := by
  obtain ⟨x,t,z,eq,b,valid⟩ := read_aligned r s rep n
  have h := TapeOod.resume (mirror r s) n c window ready.budget
  rw [b,spec_ok] at h
  rw [eq,spec_ok]
  exact ⟨z,valid,h⟩

/-- The first commitment is executable given a raw chain and proof tail.
    No transcript state, challenge sequence or oracle law is assumed. -/
def first (chain : Root) (p : Slice U8) (n : Usize) : Result (Reply Root) := do
  let t ← RustRoster.tape_buffer chain
  RustRoster.read_ood adapter ⟨p,t,[]⟩ n

theorem first_exact (chain : Root) (p : Slice U8) (n : Usize) :
    first chain p n ⦃ out =>
      ∃ z, Represents out.2.buffer z ∧
        TapeOod.answer (out.1,mirror out.2 z) =
        TapeOod.frontier n.val (TapeOod.fresh (rootBytes chain) p).view ⦄ := by
  unfold first
  apply spec_bind (reset chain)
  intro t rep
  exact exact_read ⟨p,t,[]⟩ _ rep n

/-- Rebuild the unread window from the scheduler's existing invariants.
    Only agreement of the caller's incoming physical buffer remains. -/
theorem scheduled (n : Usize) (c : Cursor) (ready : TapeSchedule.Ready 56 c)
    (t : Buffer) (rep : Represents t c.sponge) :
    let all := c.front ++ c.back.reverse
    let r : Reader := ⟨packedSlice all (by simpa [all] using ready.fits),t,c.events⟩
    RustRoster.read_ood adapter r n ⦃ out =>
      ∃ z, Represents out.2.buffer z ∧
        (TapeOod.outcome (out.1,mirror out.2 z)).map
          (fun p => (p.1,TapeOod.separate (c.front.length - 56) p.2)) =
        (TapeOod.opening n.val).run c ⦄ := by
  intro all r
  apply resume r c.sponge rep n c ready
  simp [r,all,mirror,TapeOod.Reader.view,TapeOod.joined,packed_eq,ready.clean]

/-- Start from a domain digest and a public-input digest, each 32 bytes. -/
def beginRead (iv seed : Root) (p : Slice U8) (n : Usize) : Result (Reply Root) := do
  let z ← TapeSponge.xof "FS/init" (by simp [TapeSponge.label]; decide +kernel)
    (rootBytes iv ++ rootBytes seed) (by simp [rootBytes])
  first z.1 p n

theorem begin_exact (iv seed : Root) (p : Slice U8) (n : Usize) :
    beginRead iv seed p n ⦃ out =>
      let chain := Hash.hash "FS/init" (rootBytes iv ++ rootBytes seed)
      ∃ z, Represents out.2.buffer z ∧
        TapeOod.answer (out.1,mirror out.2 z) = TapeOod.frontier n.val (TapeOod.fresh chain p).view ⦄ := by
  unfold beginRead
  apply spec_bind (TapeSponge.init_hash _ _ (by simp [rootBytes]) (by simp [rootBytes]))
  intro z eq
  apply spec_mono (first_exact z.1 p n)
  intro out h
  rwa [eq.1] at h

end Compact.Portable.TapeBufferReader
