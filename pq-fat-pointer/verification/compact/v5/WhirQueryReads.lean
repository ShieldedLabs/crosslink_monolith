module
import all TapeBufferReader
public import WhirLocations
public import WhirFront

/-! A query draw is consumed iff there remain requested positions.
    This accounts for the cached post-grinding challenge, repeated indices,
    partial last batches and exact size, including size zero. -/
@[expose] public section
namespace Compact.Portable.WhirLocations
open Aeneas Aeneas.Std Result WP RustPilot RustCheckedReads checked_reads
open FlatSpec FlatProtocol WhirFlow WhirTape WhirReads
open PositionLoop (Buffer indices)
set_option maxHeartbeats 1800000
set_option maxRecDepth 2200

variable {p : WhirFlow.Input} {t : ReaderNonce.T} {es rest : List Event}

private theorem take_eq (left batch : Usize) :
    ∃ m : Usize, (if left < batch then ok left else ok batch) = ok m ∧
      m.val = min batch.val left.val := by
  split
  · exact ⟨_,rfl,(Nat.min_eq_right (by scalar_tac)).symm⟩
  · exact ⟨_,rfl,(Nat.min_eq_left (by scalar_tac)).symm⟩

theorem loop (d c b : Usize) (pos : 0 < d.val) (width : d.val ≤ 64)
    (batch : b.val = 192/d.val) (out : Buffer) (xs : List Scalar)
    (pending : Progress p t (xs.map Event.challenge ++ rest))
    (cap : out.val.length ≤ c.val) (enough : c.val ≤ out.val.length + xs.length*b.val)
    (tight : ∀ i < xs.length, out.val.length + i*b.val < c.val) :
    ∃ qs u, queries_loop0 t d c b out = ok (qs,u) ∧
      indices qs = chunks d.val c.val xs (indices out) ∧ Progress p u rest := by
  induction xs generalizing t out with
  | nil =>
    simp only [List.length_nil,Nat.zero_mul,Nat.add_zero] at enough
    have done : ¬ out.len < c := by change ¬ out.val.length < c.val; omega
    rw [queries_loop0,ite_eq_right done]
    exact ⟨_,_,rfl,rfl,pending⟩
  | cons x xs ih =>
    obtain ⟨y,t1,read,same,next⟩ := WhirFlow.sample pending
    simp only [List.length_cons] at enough tight
    have more := tight 0 (Nat.zero_lt_succ _)
    rw [Nat.zero_mul,Nat.add_zero] at more
    rw [Nat.succ_mul] at enough
    obtain ⟨left,sub,hleft⟩ := TapeBufferReader.found
      (Usize.sub_spec (x := c) (y := out.len) cap)
    have leftVal : left.val = c.val - out.val.length := hleft.1
    obtain ⟨m,eq,hm⟩ := take_eq left b
    rw [leftVal] at hm
    have fits : m.val ≤ 192/d.val := by omega
    have used : out.val.length + m.val ≤ c.val := by omega
    have room : out.val.length + (m.val - (0#usize).val) ≤ Usize.max :=
      Nat.le_trans used (by scalar_tac)
    obtain ⟨v,push,hv⟩ := TapeBufferReader.found
      (WhirLocations.append y out d m 0#usize pos width fits (Nat.zero_le _) room)
    change indices v = indices out ++ PositionBits.indices (ReaderNonce.scalar y) d.val m.val at hv
    have len := congrArg List.length hv
    simp only [PositionLoop.length_indices,List.length_append,PositionBits.indices,List.length_map,
      List.length_range'] at len
    have tight' : ∀ i < xs.length, v.val.length + i*b.val < c.val := by
      intro i hi
      have step := tight (i+1) (Nat.succ_lt_succ hi)
      rw [Nat.succ_mul] at step
      omega
    obtain ⟨qs,u,call,answer,last⟩ := ih v next (by omega) (by omega) tight'
    refine ⟨qs,u,?_,?_,last⟩
    · rw [queries_loop0,ite_eq_left (show out.len < c from more)]
      simp only [transcript.Transcript.sample,read,bind_ok,uncurry_apply_pair,sub,eq,push,call]
    · rw [chunks,PositionLoop.length_indices,answer,hv,same,hm,batch]

theorem sample_all (d n : Usize) (pos : 0 < d.val) (width : d.val ≤ 64)
    (xs : List Scalar) (len : xs.length = (n.val + 192/d.val - 1)/(192/d.val))
    (pending : Progress p t (xs.map Event.challenge ++ rest)) :
    ∃ qs u, checked_reads.queries t d n = ok (qs,u) ∧
      indices qs = chunks d.val n.val xs [] ∧ Progress p u rest := by
  obtain ⟨b,div,hb⟩ := UScalar.div_spec 192#usize (Nat.ne_of_gt pos)
  change b.val = 192/d.val at hb
  rw [← hb] at len
  have nz : 0 < b.val := by rw [hb]; exact Nat.div_pos (by omega) pos
  obtain ⟨all,tight⟩ := PositionBits.draw_count n.val b.val nz
  rw [← len] at all tight
  have nonzero : (d != 0#usize) = true := by simp; scalar_tac
  have small : (d <= 64#usize) = true := by simp; scalar_tac
  simp only [checked_reads.queries,nonzero,small,eq_self,massert_True,div,bind_ok]
  exact loop d n b pos width hb _ xs pending (Nat.zero_le _) (by simpa [alloc.vec.Vec.with_capacity] using all)
    (by simpa [alloc.vec.Vec.with_capacity] using tight)

theorem replay (g : Shape) (small : g.mu ≤ 30)
    (v : FlatProtocol.Level) (member : v ∈ levels g) (q : Query)
    (pending : Progress p t es) (read : q.Reads v es rest)
    (known : ∃ root, Bound p.roots root v q)
    (depth count : Usize) (hd : depth.val = v.depth) (hc : count.val = v.count) :
    ∃ qs u, checked_reads.queries t depth count = ok (qs,u) ∧
      indices qs = q.indices ∧ Progress p u (q.suffix v rest) := by
  obtain ⟨pos,width,_,_⟩ := PositionRoute.level_bounds g small v member
  obtain ⟨len,segment⟩ := sequence _ _ challenge_read read.draws
  rw [segment] at pending
  change q.draws.length = NativePositions.draws v at len
  obtain ⟨qs,u,call,out,after⟩ := sample_all depth count (by omega) (by omega)
    q.draws (by rw [hd,hc]; exact len) pending
  obtain ⟨_,_,_,_,cap⟩ := known
  obtain ⟨_,_,_,_,_,captured,earlier,_⟩ := cap.checked
  have dims : 0 < v.depth ∧ v.depth ≤ 64 := by omega
  rw [hd,hc] at out
  exact ⟨qs,u,call,out.trans (responds dims captured earlier).symm,after⟩

end Compact.Portable.WhirLocations
