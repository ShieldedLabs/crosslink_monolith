module
public import LinksTape.Funs
/-! Read two physical coefficients and the dependent challenge for each
    row in order. The hypothesis supplies the first-pass frontier, with
    an arbitrary untouched continuation after the final challenge. -/
@[expose] public section
namespace RustLinksTape
open Aeneas Aeneas.Std Result WP alloc.vec FlatSpec FlatProtocol
open Compact.Portable Compact.Portable.NativeInitial
open FlatProtocol.Algebra (Round)
open RustPackDot (value)
noncomputable section
set_option maxHeartbeats 1550000

abbrev LinkRound := ops.F192 × ops.F192 × ops.F192
def decoded (row : LinkRound) : Round := ⟨value row.1,value row.2.1,value row.2.2⟩

theorem word (x : ReaderNonce.E) :
    value (fromWords (fromNative x)) = ReaderNonce.scalar x := WhirFlow.agreement x

variable {raw : Bytes} {last : Cursor} {t : ops.Transcript} {tail : List Event}

theorem read_more (rs : List Round) (n : Usize) (p : Vec LinkRound)
    (count : p.val.length + rs.length = n.val)
    (pending : Pending raw last t (rs.flatMap WhirTape.encode ++ tail)) :
    read_rounds_loop t n p ⦃ out =>
      ∃ v, out.1 = .Ok v ∧ v.val.map decoded = p.val.map decoded ++ rs ∧
        Pending raw last out.2 tail ⦄ := by
  induction rs generalizing t p with
  | nil =>
    have stop : ¬ p.len < n := by
      change ¬ p.len.val < n.val
      rw [Vec.len_val]
      change ¬ p.val.length < n.val
      simp only [List.length_nil,Nat.add_zero] at count
      omega
    rw [read_rounds_loop.eq_def,ite_eq_right stop,spec_ok]
    exact ⟨p,rfl,by rw [List.append_nil],pending⟩
  | cons r rs ih =>
    rw [List.length_cons] at count
    have go : p.len < n := by
      change p.len.val < n.val
      rw [Vec.len_val]
      change p.val.length < n.val
      omega
    obtain ⟨a,_,one,ha,h⟩ := Pending.value pending
    obtain ⟨c,_,two,hc,h⟩ := Pending.value h
    obtain ⟨z,u,three,hz,h⟩ := Pending.sample h
    rw [read_rounds_loop.eq_def,ite_eq_left go]
    simp only [ops.Transcript.next_scalar,ops.Transcript.sample,one,two,three,
      bind_ok,uncurry_apply_pair,core.result.Result.Insts.CoreOpsTry.branch,ops.from_scalar]
    let row : LinkRound := (fromWords (fromNative a),fromWords (fromNative c),fromWords (fromNative z))
    have room : p.val.length + 1 ≤ Usize.max := by
      have bound : n.val ≤ Usize.max := by scalar_tac
      omega
    apply spec_bind (Vec.push_spec p row room)
    intro v hv
    have size : v.val.length + rs.length = n.val := by
      rw [hv,List.length_append,List.length_singleton]
      omega
    apply spec_mono (ih v size h)
    intro out
    rintro ⟨w,eq,same,next⟩
    refine ⟨w,eq,?_,next⟩
    have agree : decoded row = r := by
      simp only [decoded,row,word,ha,hc,hz]
    rw [same,hv,List.map_append,List.map_singleton,agree,List.append_assoc,List.singleton_append]

theorem read_checked (rs : List Round) (n : Usize) (count : n.val = rs.length)
    (pending : Pending raw last t (rs.flatMap WhirTape.encode ++ tail)) :
    read_rounds t n ⦃ out => ∃ v, out.1 = .Ok v ∧ v.val.map decoded = rs ∧
      Pending raw last out.2 tail ⦄ := by
  unfold read_rounds
  exact read_more rs n (Vec.with_capacity LinkRound n)
    (by simp [Vec.with_capacity,Vec.new,count]) pending

end
end RustLinksTape
