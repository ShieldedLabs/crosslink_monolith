module
import all Init.Control.State
import all Init.Control.Option
import all ReaderSamples
import all TapeSchedule
public import ReaderSamples
public import FrontReader
public import PositionMachine
public import ReaderLevel

/-!
Use the translated transcript sample for each call from the translated
geometry loop. The Rust trait wrapper in engine/src/flat/v5.rs copies
the returned field's three limbs in order. The wrapper is modeled here
and remains a source-review boundary. No challenge oracle is assumed.
-/
@[expose] public section
namespace Compact.Portable.NativePositions
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol ReaderNonce ReaderTranscript RustNonce
set_option maxHeartbeats 950000

def adapter : RustGeometry.Sampler T where
  sample_words t := do
    let (x,u) ← transcript.Transcript.sample t
    ok ((x.c0,x.c1,x.c2),u)

theorem sample_words (t : T) (c : Cursor) (s : FrontReader.State t c) :
    adapter.sample_words t ⦃ out =>
      challenge.run c = some (PositionLoop.scalar out.1,TapeOod.advance c) ∧
      FrontReader.State out.2 (TapeOod.advance c) ∧ SampleFrame t out.2 ∧
      out.2.sponge.ground = none ∧
      ∀ x, t.sponge.ground = some x → out.1 = limbs x ⦄ := by
  obtain ⟨⟨x,u⟩,eq,step,next,_⟩ := found (FrontReader.sample t c s)
  have h := ReaderTranscript.once t c s.window
  rw [eq,spec_ok] at h
  simp only [adapter,eq,bind_ok,uncurry_apply_pair,spec_ok]
  exact ⟨step,next,h.1,h.2.1,fun y hy => congrArg limbs (h.2.2 y hy)⟩

def draws (v : FlatProtocol.Level) : Nat :=
  let b := 192 / v.depth
  (v.count + b - 1) / b

def after (v : FlatProtocol.Level) (c : Cursor) : Cursor := TapeOod.draws (draws v) c

private def part (d x n : Nat) : Walk (List Nat) := pure (PositionBits.indices x d n)

/-- Remove only the unused tail of the last draw in the specification.
    The equality includes the full stateful sampling schedule. -/
private theorem schedule (v : FlatProtocol.Level) (pos : 0 < v.depth) (width : v.depth ≤ 64) :
    FlatProtocol.positions v =
      PositionBits.bounded challenge (part v.depth) v.depth v.count (List.range' 0 (draws v)) [] := by
  have eq := PositionBits.bounded_eq challenge (part v.depth) v.depth v.count
    (fun _ _ _ => rfl) (List.range' 0 (draws v)) []
  rw [List.reverse_nil,List.take_nil] at eq
  rw [eq]
  simp only [FlatProtocol.positions,PositionBits.full,draws,
    _root_.Std.Legacy.Range.forIn_eq_forIn_range',_root_.Std.Legacy.Range.size,
    Nat.sub_zero,Nat.add_sub_cancel,Nat.div_one]
  simp [guard,pos,width]
  rfl

private theorem play (d cap : Nat) (is : List Nat) (acc : List Nat)
    (room : acc.length ≤ cap) (valid : ∀ i ∈ acc, i < 2^d)
    (t : T) (c : Cursor) (s : FrontReader.State t c) :
    ∃ xs u, PositionLoop.play adapter d cap is.length acc t = ok (.Ok xs,u) ∧
      (PositionBits.bounded challenge (part d) d cap is acc).run c =
        some (xs,TapeOod.draws is.length c) ∧
      FrontReader.State u (TapeOod.draws is.length c) ∧ SampleFrame t u ∧
      xs.length = min cap (acc.length + is.length * (192/d)) ∧
      ∀ i ∈ xs, i < 2^d := by
  induction is generalizing acc t c with
  | nil =>
    exact ⟨acc,t,rfl,rfl,s,⟨rfl,rfl,rfl,rfl⟩,by simp [Nat.min_eq_right room],valid⟩
  | cons i is ih =>
    obtain ⟨⟨x,u⟩,eq,draw,next,frame,_,_⟩ := found (sample_words t c s)
    let batch := PositionBits.indices (PositionLoop.scalar x) d (min (192/d) (cap-acc.length))
    have len : batch.length = min (192/d) (cap-acc.length) := by simp [batch,PositionBits.indices]
    have fits : (acc ++ batch).length ≤ cap := by rw [List.length_append,len]; omega
    have bounds : ∀ j ∈ acc ++ batch, j < 2^d := by
      refine List.forall_mem_append.mpr ⟨valid,?_⟩
      intro j hj
      obtain ⟨k,_,rfl⟩ := List.mem_map.mp hj
      exact Nat.mod_lt _ (Nat.pow_pos (by decide))
    obtain ⟨ys,z,run,walk,state,rest,size,range⟩ := ih (acc ++ batch) fits bounds u _ next
    refine ⟨ys,z,?_,?_,state,?_,?_,range⟩
    · simp only [List.length_cons,PositionLoop.play,eq,bind_ok,uncurry_apply_pair]
      exact run
    · simp only [PositionBits.bounded,part,pure_bind,StateT.run_bind,draw]
      exact walk
    · exact ⟨rest.proof.trans frame.proof,rest.read.trans frame.read,
        rest.paths.trans frame.paths,rest.mode.trans frame.mode⟩
    · rw [size,List.length_append,len,List.length_cons,Nat.succ_mul]
      omega

private theorem restore {r : Result (PositionLoop.Reply T PositionLoop.Buffer)}
    {xs : List Nat} {u : T} (h : PositionLoop.observe r = ok (.Ok xs,u)) :
    ∃ qs, r = ok (.Ok qs,u) ∧ PositionLoop.indices qs = xs := by
  cases r using Result.cases with
  | ret out =>
    rcases out with ⟨q,t⟩
    cases q with
    | Err e => simp [PositionLoop.observe] at h
    | Ok qs =>
      simp [PositionLoop.observe] at h
      exact ⟨qs,by rw [h.2],h.1⟩
  | div => simp [PositionLoop.observe] at h
  | vis => simp [PositionLoop.observe] at h

/-- Exact position order, all repeated occurrences, and the same number
    of full transcript draws. State includes the physical byte bound,
    scalar reserve and correspondence of the captured record. -/
structure Exact (t : T) (c : Cursor) (v : FlatProtocol.Level)
    (qs : PositionLoop.Buffer) (u : T) : Prop where
  depth : 0 < v.depth ∧ v.depth ≤ 64
  run : (FlatProtocol.positions v).run c = some (PositionLoop.indices qs,after v c)
  state : FrontReader.State u (after v c)
  frame : SampleFrame t u
  size : qs.val.length = v.count
  range : ∀ i ∈ PositionLoop.indices qs, i < 2^v.depth

variable {t u : T} {c : Cursor} {v : FlatProtocol.Level} {qs : PositionLoop.Buffer}

theorem Exact.kept (h : Exact t c v qs u) : FrontReader.Kept t u :=
  ⟨congrArg transcript.Read.openings h.frame.read,h.frame.paths,h.frame.mode⟩

theorem after_shape (v : FlatProtocol.Level) (c : Cursor) :
    (after v c).front = c.front ∧ (after v c).back = c.back ∧
    (after v c).events.length = c.events.length + draws v :=
  TapeOod.draws_shape _ _

private theorem positive_draws (d n : Nat) (pos : 0 < d) (width : d ≤ 64) (nonzero : 0 < n) :
    0 < (n+192/d-1)/(192/d) := by
  have b := Nat.div_pos (show d ≤ 192 by omega) pos
  exact Nat.div_pos (by omega) b

/-- The first draw can be served from the pending nonce challenge. No
    empty-cache premise on the initial transcript or cursor is needed. -/
theorem Exact.clear (h : Exact t c v qs u) (nonzero : 0 < v.count) :
    u.sponge.ground = none ∧ (after v c).ground = none := by
  have positive : 0 < draws v := positive_draws _ _ h.depth.1 h.depth.2 nonzero
  have clean : (after v c).ground = none := by
    unfold after
    cases eq : draws v with
    | zero => omega
    | succ n => exact TapeSchedule.draws_clean n (TapeOod.advance c) rfl
  exact ⟨by simpa using h.state.window.cached.trans clean,clean⟩

theorem Exact.ready (h : Exact t c v qs u) (nonzero : 0 < v.count) {remaining : Nat}
    (budget : remaining ≤ c.front.length ∨ c.back = []) :
    TapeSchedule.Ready remaining (after v c) := by
  obtain ⟨front,back,_⟩ := after_shape v c
  refine ⟨by rw [front,back]; exact budget,?_,(h.clear nonzero).2⟩
  have bound := h.state.count
  unfold Bounded at bound
  rw [h.state.window.unread,List.length_append,List.length_reverse] at bound
  omega

/-- The comparison holds for all legal depths and all machine counts.
    At this generality Aeneas abstracts allocation success. -/
theorem positions (t : T) (c : Cursor) (s : FrontReader.State t c)
    (v : FlatProtocol.Level) (d n : Usize) (hd : d.val = v.depth) (hn : n.val = v.count)
    (pos : 0 < v.depth) (width : v.depth ≤ 64) :
    RustGeometry.positions adapter t d n ⦃ out =>
      ∃ qs, out.1 = .Ok qs ∧ Exact t c v qs out.2 ⦄ := by
  obtain ⟨xs,z,run,walk,state,frame,size,range⟩ :=
    play v.depth v.count (List.range' 0 (draws v)) [] (Nat.zero_le _) (by simp) t c s
  rw [List.length_range'] at run walk state size
  have obs : PositionLoop.observe (RustGeometry.positions adapter t d n) = ok (.Ok xs,z) := by
    rw [PositionLoop.positions_eq,PositionLoop.expected,hd,hn,ite_eq_left ⟨pos,width⟩]
    exact run
  obtain ⟨buf,actual,indices⟩ := restore obs
  rw [actual,spec_ok]
  refine ⟨buf,rfl,⟨⟨pos,width⟩,?_,state,frame,?_,?_⟩⟩
  · rw [schedule v pos width,indices]
    exact walk
  · have cover := (PositionBits.draw_count v.count (192/v.depth)
      (Nat.div_pos (by omega) pos)).1
    rw [← PositionLoop.length_indices,indices,size,List.length_nil,Nat.zero_add]
    exact Nat.min_eq_left cover
  · rw [indices]
    exact range

/-- The supported v5 table needs at most 226 u64 slots, excluding
    allocator metadata. No other vectors are allocated by positions. -/
theorem supported (g : Shape) (small : g.mu ≤ 30)
    (v : FlatProtocol.Level) (member : v ∈ levels g)
    (d n : Usize) (hd : d.val = v.depth) (hn : n.val = v.count)
    (t : T) (c : Cursor) (s : FrontReader.State t c) :
    RustGeometry.positions adapter t d n ⦃ out =>
      ∃ qs, out.1 = .Ok qs ∧ Exact t c v qs out.2 ∧
        8 * qs.val.length ≤ 1808 ∧ out.2.sponge.ground = none ∧
        ∀ remaining, remaining ≤ c.front.length ∨ c.back = [] →
          TapeSchedule.Ready remaining (after v c) ⦄ := by
  obtain ⟨pos,width,count,_⟩ := PositionRoute.level_bounds g small v member
  apply spec_mono (positions t c s v d n hd hn pos (by omega))
  rintro out ⟨buf,eq,h⟩
  refine ⟨buf,eq,h,?_,(h.clear count).1,fun _ budget => h.ready count budget⟩
  rw [h.size]
  exact PositionMachine.storage g small v member

/-- Every level of every supported signer count has representable
    arguments and a terminating, bounded result for a represented reader. -/
theorem signers (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024)
    (v : FlatProtocol.Level) (member : v ∈ levels (shape k))
    (t : T) (c : Cursor) (s : FrontReader.State t c) :
    ∃ (d n : Usize) (qs : PositionLoop.Buffer) (u : T),
      d.val = v.depth ∧ n.val = v.count ∧
      RustGeometry.positions adapter t d n = ok (.Ok qs,u) ∧
      Exact t c v qs u ∧ 8 * qs.val.length ≤ 1808 ∧ u.sponge.ground = none ∧
      ∀ remaining, remaining ≤ c.front.length ∨ c.back = [] →
        TapeSchedule.Ready remaining (after v c) := by
  have small := (ReaderLevel.signer_bounds k lo hi).1.2
  obtain ⟨_,depth,_,count⟩ := PositionRoute.level_bounds (shape k) small v member
  let d := machine v.depth (show fitsWord v.depth from depth.trans (by scalar_tac))
  let n := machine v.count (show fitsWord v.count from count.trans (by scalar_tac))
  obtain ⟨⟨result,u⟩,eq,qs,okq,post⟩ := found (supported (shape k) small v member d n rfl rfl t c s)
  dsimp only at okq
  subst result
  exact ⟨d,n,qs,u,rfl,rfl,eq,post⟩

/-- Depth rejection precedes any allocation and any call to the sampler. -/
theorem invalid_depth (v : FlatProtocol.Level) (d n : Usize) (hd : d.val = v.depth)
    (bad : ¬ (0 < v.depth ∧ v.depth ≤ 64)) (t : T) (c : Cursor) :
    RustGeometry.positions adapter t d n = ok (.Err .Depth,t) ∧
    (FlatProtocol.positions v).run c = none := by
  constructor
  · unfold RustGeometry.positions
    split
    · rfl
    split
    · rfl
    · exfalso
      scalar_tac
  · simp [FlatProtocol.positions,guard,bad]
    rfl

/-- Zero count preserves even a pending challenge. This does not require
    a represented reader, since the first callback is never reached. -/
theorem zero (d : Usize) (pos : 0 < d.val) (width : d.val ≤ 64) (t : T) :
    RustGeometry.positions adapter t d 0#usize ⦃ out =>
      ∃ qs, out = (.Ok qs,t) ∧ qs.val = [] ⦄ := by
  have batch := Nat.div_pos (show d.val ≤ 192 by omega) pos
  have obs : PositionLoop.observe (RustGeometry.positions adapter t d 0#usize) =
      ok (.Ok [],t) := by
    rw [PositionLoop.positions_eq,PositionLoop.expected,ite_eq_left ⟨pos,width⟩]
    dsimp only
    rw [show ((0#usize).val + 192/d.val - 1)/(192/d.val) = 0 from
      Nat.div_eq_of_lt (by change 0 + 192/d.val - 1 < 192/d.val; omega)]
    rfl
  obtain ⟨qs,run,empty⟩ := restore obs
  rw [run,spec_ok]
  exact ⟨qs,rfl,by simpa using congrArg List.length empty⟩

end Compact.Portable.NativePositions
