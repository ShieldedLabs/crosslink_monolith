module
public import ReaderPositions
public import RustGeometry

/-!
Machine-level bounds and exact loop semantics for geometry::positions.
The sampler is arbitrary. Vec is the library's logical sequence model,
without a claim about allocation success or a concrete memory layout.
-/
@[expose] public section
namespace Compact.Portable.PositionLoop
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP
set_option maxHeartbeats 1200000
set_option maxRecDepth 2048

abbrev Buffer := alloc.vec.Vec U64

def indices (out : Buffer) : List Nat := out.val.map UScalar.val
def scalar (x : TapeDigest.Triple) : Nat := TapeScalar.pack (TapeDigest.triple x)

@[simp] theorem length_indices (out : Buffer) : (indices out).length = out.val.length := by
  simp [indices]

/-- All complete low-first index groups are appended to the existing
    vector in order. The vector never grows beyond the requested capacity. -/
theorem append_loop (x : TapeDigest.Triple) (out : Buffer) (d m j : Usize)
    (pos : 0 < d.val) (width : d.val ≤ 64) (take : m.val ≤ 192/d.val)
    (le : j.val ≤ m.val) (room : out.val.length + (m.val-j.val) ≤ Usize.max) :
    RustGeometry.append_loop out x d m j ⦃ p =>
      p.1 = true ∧ indices p.2 = indices out ++
        (List.range' j.val (m.val-j.val)).map (PositionBits.field (scalar x) d.val) ⦄ := by
  rw [RustGeometry.append_loop]
  split
  · have more : j.val < m.val := by scalar_tac
    have valid := Nat.lt_of_lt_of_le more take
    apply spec_bind (ReaderPositions.position x d j)
    rintro (_ | q) h
    · simp [ReaderPositions.expected,pos,width,valid] at h
    unfold ReaderPositions.expected at h
    rw [ite_eq_left ⟨pos,width,valid⟩,Option.map_some,Option.some.injEq] at h
    apply spec_bind (alloc.vec.Vec.push_spec out q (by omega))
    intro v hv
    apply spec_bind (Usize.add_spec (x := j) (y := 1#usize) (by scalar_tac))
    intro k hk
    change k.val = j.val + 1 at hk
    have next : v.val.length = out.val.length + 1 := by simp [hv]
    apply spec_mono (append_loop x v d m k pos width take (by omega) (by omega))
    intro p hp
    refine ⟨hp.1,?_⟩
    rw [hp.2,show m.val-j.val = (m.val-k.val)+1 by omega,List.range'_succ]
    simp only [indices,hv,List.map_append,List.map_nil,h,scalar,List.map_cons,hk,
      List.append_assoc,List.cons_append,List.nil_append]
  · have eq : m.val = j.val := by scalar_tac
    simp [eq]
termination_by m.val - j.val
decreasing_by omega

theorem append (x : TapeDigest.Triple) (out : Buffer) (d m : Usize)
    (pos : 0 < d.val) (width : d.val ≤ 64) (take : m.val ≤ 192/d.val)
    (room : out.val.length + m.val ≤ Usize.max) :
    RustGeometry.append out x d m ⦃ p =>
      p.1 = true ∧ indices p.2 = indices out ++ PositionBits.indices (scalar x) d.val m.val ⦄ := by
  exact append_loop x out d m 0#usize pos width take (Nat.zero_le _) room

private theorem found {α : Type} {x : Result α} {P : α → Prop}
    (h : spec x P) : ∃ a, x = ok a ∧ P a := by
  cases x using Result.cases with
  | ret a => exact ⟨a,rfl,(spec_ok _).mp h⟩
  | vis => simp at h
  | div => simp at h

private theorem take_eq (left batch : Usize) :
    ∃ m : Usize, (if left < batch then ok left else ok batch) = ok m ∧
      m.val = min batch.val left.val := by
  split
  · exact ⟨_,rfl,(Nat.min_eq_right (by scalar_tac)).symm⟩
  · exact ⟨_,rfl,(Nat.min_eq_left (by scalar_tac)).symm⟩

variable {S : Type}

abbrev Reply (S A : Type) := core.result.Result A RustGeometry.PositionError × S

/-- Observe all outputs including ordinary rejection and final state.
    No effectful callback is erased. -/
def observe (x : Result (Reply S Buffer)) : Result (Reply S (List Nat)) := do
  let (q,t) ← x
  match q with
  | .Ok v => ok (.Ok (indices v),t)
  | .Err e => ok (.Err e,t)

variable (r : RustGeometry.Sampler S)

/-- One complete sample draw per batch, appending only the still needed
    prefix. The state and effects of each sampler call feed the next. -/
def play (d cap : Nat) : Nat → List Nat → S → Result (Reply S (List Nat))
  | 0, acc, t => ok (.Ok acc,t)
  | n+1, acc, t => do
    let (x,u) ← r.sample_words t
    let take := min (192/d) (cap - acc.length)
    play d cap n (acc ++ PositionBits.indices (scalar x) d take) u

theorem play_eq (t : S) (d c b n : Usize) (out : Buffer)
    (pos : 0 < d.val) (width : d.val ≤ 64) (batch : b.val = 192/d.val)
    (cap : out.val.length ≤ c.val) :
    observe (RustGeometry.positions_loop r t d c b n out) =
      play r d.val c.val n.val (indices out) t := by
  rw [RustGeometry.positions_loop]
  split
  · have positive : 1 ≤ n.val := by scalar_tac
    obtain ⟨left,sub,hleft⟩ := found
      (Usize.sub_spec (x := c) (y := alloc.vec.Vec.len out) cap)
    have leftVal : left.val = c.val - out.val.length := hleft.1
    obtain ⟨m,eq,hm⟩ := take_eq left b
    rw [leftVal,batch] at hm
    have fits : m.val ≤ 192/d.val := by omega
    have used : out.val.length + m.val ≤ c.val := by omega
    have room : out.val.length + m.val ≤ Usize.max :=
      Nat.le_trans used (by scalar_tac)
    obtain ⟨k,dec,hk⟩ := found (Usize.sub_spec (x := n) (y := 1#usize) positive)
    have step : n.val = k.val+1 := by
      change k.val = n.val - 1 ∧ _ at hk
      omega
    rw [step,play]
    simp only [observe,Aeneas.Std.bind_assoc]
    apply congrArg (Aeneas.Std.bind (r.sample_words t))
    funext a
    rcases a with ⟨x,u⟩
    obtain ⟨⟨flag,v⟩,read,hv⟩ := found (append x out d m pos width fits room)
    change flag = true ∧ indices v = _ at hv
    have length := congrArg List.length hv.2
    simp only [length_indices,List.length_append,PositionBits.indices,List.length_map,
      List.length_range'] at length
    have ih := play_eq u d c b k v pos width batch (by omega)
    unfold observe at ih
    simp only [uncurry_apply_pair,sub,bind_ok,eq,read,hv.1,ite_true,dec]
    rw [ih,hv.2,hm,length_indices]
  · have zero : n.val = 0 := by scalar_tac
    simp only [zero,play,observe,bind_ok,uncurry_apply_pair]
termination_by n.val
decreasing_by omega

def expected (t : S) (d c : Nat) : Result (Reply S (List Nat)) :=
  if 0 < d ∧ d ≤ 64 then
    let b := 192/d
    play r d c ((c+b-1)/b) [] t
  else ok (.Err .Depth,t)

/-- Error, first sample, number of draws, order and final batch are exact.
    The equality makes no assumption on success of the sampler. -/
theorem positions_eq (t : S) (d c : Usize) :
    observe (RustGeometry.positions r t d c) = expected r t d.val c.val := by
  rw [RustGeometry.positions,expected]
  split
  · have h : ¬ 0 < d.val := by scalar_tac
    simp only [h,false_and,ite_false,observe,bind_ok,uncurry_apply_pair]
  split
  · have h : ¬ d.val ≤ 64 := by scalar_tac
    simp only [h,and_false,ite_false,observe,bind_ok,uncurry_apply_pair]
  have pos : 0 < d.val := by scalar_tac
  have width : d.val ≤ 64 := by scalar_tac
  obtain ⟨b,div,hb⟩ := UScalar.div_spec 192#usize (Nat.ne_of_gt pos)
  change b.val = 192/d.val at hb
  have nz : b.val ≠ 0 := by rw [hb]; exact Nat.ne_of_gt (Nat.div_pos (by omega) pos)
  obtain ⟨n,ceil,hn⟩ := found (core.num.Usize.div_ceil.spec c b nz)
  rw [Nat.ceilDiv_eq_add_pred_div,hb] at hn
  simp only [div,bind_ok,ceil,pos,width,and_self,ite_true]
  rw [play_eq r t d c b n _ pos width hb (Nat.zero_le _),hn]
  rfl

/-- A total sampler supplies exactly the declared number of outputs.
    No allocation, platform capacity or failure assumptions are folded into
    the arithmetic proof. -/
theorem play_size (total : ∀ s, ∃ x, r.sample_words s = ok x)
    (d c n : Nat) (xs : List Nat) (t : S) (cap : xs.length ≤ c) :
    ∃ ys u, play r d c n xs t = ok (.Ok ys,u) ∧
      ys.length = min c (xs.length + n*(192/d)) := by
  induction n generalizing xs t with
  | zero => exact ⟨xs,t,rfl,by simp [Nat.min_eq_right cap]⟩
  | succ n ih =>
    obtain ⟨⟨x,u⟩,draw⟩ := total t
    let batch := PositionBits.indices (scalar x) d (min (192/d) (c-xs.length))
    have length : batch.length = min (192/d) (c-xs.length) := by simp [batch,PositionBits.indices]
    obtain ⟨ys,z,rest,size⟩ := ih (xs ++ batch) u (by rw [List.length_append,length]; omega)
    refine ⟨ys,z,?_,?_⟩
    · simp only [play,draw,bind_ok,uncurry_apply_pair]
      exact rest
    · rw [size,List.length_append,length,Nat.succ_mul]
      omega

theorem positions_size (total : ∀ s, ∃ x, r.sample_words s = ok x)
    (t : S) (d c : Usize) (pos : 0 < d.val) (width : d.val ≤ 64) :
    ∃ ys u, observe (RustGeometry.positions r t d c) = ok (.Ok ys,u) ∧ ys.length = c.val := by
  let b := 192 / d.val
  have cover := (PositionBits.draw_count c.val b (Nat.div_pos (by omega) pos)).1
  obtain ⟨ys,u,eq,size⟩ := play_size r total d.val c.val ((c.val+b-1)/b) [] t (by simp)
  rw [positions_eq,expected,ite_eq_left ⟨pos,width⟩]
  exact ⟨ys,u,eq,by rw [size,List.length_nil,Nat.zero_add]; exact Nat.min_eq_left cover⟩

end Compact.Portable.PositionLoop
