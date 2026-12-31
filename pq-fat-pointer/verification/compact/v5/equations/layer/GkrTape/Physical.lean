module
public import GkrTape.Funs

/-! Exact reduction of each physical gate or word round, starting at
    the front cursor reached by the checked sumcheck. -/
@[expose] public section
namespace RustGkrTape
open Aeneas Aeneas.Std Result WP FlatSpec FlatProtocol
open FlatProtocol.Algebra (Round fold)
open Compact.Portable Compact.Portable.NativeInitial
open ScalarBridge (scalar Message decoded fold_correct)
open RustReduction (value)
open alloc.vec
set_option maxHeartbeats 1750000
set_option maxRecDepth 2400

variable {raw : Bytes} {last : Cursor} {t : ReaderNonce.T} {tail : List Event}

theorem next (x : ReaderNonce.E) : from_scalar (scalarWords x) = ok (RustStackTape.word x) := rfl

theorem given (x : ReaderNonce.E) : RustWide.toE (RustStackTape.word x) = WhirFlow.element x := rfl

theorem update (s : ops.F192) (a c r : ReaderNonce.E) (round : Round)
    (ha : ReaderNonce.scalar a = round.a)
    (hc : ReaderNonce.scalar c = round.c)
    (hr : ReaderNonce.scalar r = round.t) :
    value (RustWide.ofE
      (ScalarBridge.roundStep (RustWide.toE s)
        ⟨WhirFlow.element a,WhirFlow.element c,WhirFlow.element r⟩)) =
    fold [round] (value s) := by
  let msg : Message := ⟨WhirFlow.element a,WhirFlow.element c,WhirFlow.element r⟩
  have same : decoded msg = round := by
    cases round
    simp only [msg,decoded,WhirFlow.agreement,ha,hc,hr]
  rw [value,RustGkrLayer.canonical,value]
  simpa only [List.foldl_cons,List.foldl_nil,List.map_singleton,same] using
    fold_correct [msg] (RustWide.toE s)

theorem layer_loop (rs : List Round) (s : ops.F192) (p : Vec ops.F192)
    (n : Usize) (count : n.val = rs.length)
    (room : p.val.length + rs.length ≤ Usize.max)
    (pending : Pending raw last t (rs.flatMap WhirTape.encode ++ tail)) :
    read_layer_loop t s p n ⦃ out =>
      ∃ point endClaim, out.1 = .Ok (point,endClaim) ∧
        point.val.map value = p.val.map value ++ rs.map Round.t ∧
        value endClaim = fold rs (value s) ∧ Pending raw last out.2 tail ⦄ := by
  induction rs generalizing t s p n with
  | nil =>
    have zero : n = 0#usize := UScalar.eq_of_val_eq count
    subst n
    rw [read_layer_loop.eq_def]
    simp only [bne_self_eq_false,Bool.false_eq_true,ite_false,spec_ok]
    exact ⟨p,s,rfl,by simp,rfl,pending⟩
  | cons m rs ih =>
    have nz : n ≠ 0#usize := by scalar_tac
    have test : (n != 0#usize) = true := by simp [nz]
    obtain ⟨a,_,one,ha,h⟩ := Pending.value pending
    obtain ⟨c,_,two,hc,h⟩ := Pending.value h
    obtain ⟨r,u,three,hr,h⟩ := Pending.sample h
    rw [read_layer_loop.eq_def]
    simp only [test,ite_true,ops.Transcript.next_scalar,ops.Transcript.sample,
      one,two,three,bind_ok,uncurry_apply_pair,core.result.Result.Insts.CoreOpsTry.branch,next,
      ops.F192.Insts.CoreOpsArithAddF192F192.add,ops.F192.Insts.CoreOpsArithMulF192F192.mul]
    rw [RustWide.add_ok,bind_ok,RustWide.times_ok,bind_ok,RustWide.add_ok,bind_ok,
      RustWide.times_ok,bind_ok,RustWide.add_ok,bind_ok]
    simp only [given,RustGkrLayer.canonical]
    apply spec_bind (Vec.push_spec p (RustStackTape.word r) (by simp only [List.length_cons] at room; omega))
    intro v hv
    apply spec_bind (Usize.sub_spec (x := n) (y := 1#usize) (by scalar_tac))
    intro k hk
    have len : k.val = rs.length := by scalar_tac
    have cap : v.val.length + rs.length ≤ Usize.max := by
      simp only [hv,List.length_append,List.length_singleton]
      simp only [List.length_cons] at room
      omega
    let msg : Message := ⟨WhirFlow.element a,WhirFlow.element c,WhirFlow.element r⟩
    apply spec_mono (ih (RustWide.ofE (ScalarBridge.roundStep (RustWide.toE s) msg)) v k len cap h)
    rintro ⟨result,post⟩ ⟨point,endClaim,eq,same,claim,done⟩
    refine ⟨point,endClaim,eq,?_,?_,done⟩
    · simpa only [hv,List.map_append,List.map_cons,List.map_nil,List.append_assoc,
        List.singleton_append,RustStackTape.word_value,hr] using same
    · rw [claim,update s a c r m ha hc hr]
      rfl

theorem layer (rs : List Round) (s : ops.F192) (n : Usize) (count : n.val = rs.length)
    (pending : Pending raw last t (rs.flatMap WhirTape.encode ++ tail)) :
    read_layer t n s ⦃ out =>
      ∃ point endClaim, out.1 = .Ok (point,endClaim) ∧ point.val.map value = rs.map Round.t ∧
        value endClaim = fold rs (value s) ∧ Pending raw last out.2 tail ⦄ := by
  unfold read_layer
  exact layer_loop rs s (Vec.with_capacity ops.F192 n) n count
    (by simp [Vec.with_capacity,Vec.new]; scalar_tac) pending

end RustGkrTape
