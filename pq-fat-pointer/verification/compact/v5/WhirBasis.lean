module
import all TapeBufferReader
import all WhirPowers
public import WhirNorm
public import WhirMonomial

/-! Exact capacity, order and products for the extracted monomial vector.
    Each pass reads only the old prefix while the new half is appended. -/
@[expose] public section
namespace Compact.Portable.WhirFold
open Aeneas Aeneas.Std Result WP alloc.vec ScalarBridge RustCheckedFold
open FlatProtocol FlatProtocol.Algebra
set_option maxHeartbeats 1650000
set_option maxRecDepth 2200

private theorem grow (bs : Vec E) (w : E) (n i : Usize) (xs : List E)
    (small : n.val ≤ 16) (size : xs.length = n.val) (pos : i.val ≤ n.val)
    (seen : bs.val = xs ++ (xs.take i.val).map (fun x => times x w)) :
    checked_fold.doubled_loop bs w n i ⦃ out =>
      out.val = xs ++ xs.map (fun x => times x w) ⦄ := by
  rw [checked_fold.doubled_loop]
  split
  · have lt : i.val < n.val := by scalar_tac
    have fits : i.val < xs.length := by omega
    have length : bs.val.length = n.val + i.val := by
      rw [seen,List.length_append,List.length_map,List.length_take,size,Nat.min_eq_left pos]
    obtain ⟨x,read,hx⟩ := TapeBufferReader.found (Vec.index_usize_spec bs i (by change i.val < bs.val.length; omega))
    have eq : x = xs[i.val] := by
      rw [hx]
      simp only [seen,List.getElem_append_left fits]
    rw [eq] at read
    obtain ⟨next,add,hnext⟩ := TapeBufferReader.found
      (Vec.push_spec bs (times xs[i.val] w) (by rw [length]; scalar_tac))
    obtain ⟨j,inc,hj⟩ := TapeBufferReader.found
      (Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac))
    change j.val = i.val + 1 at hj
    simp only [Vec.index_slice_index,read,field.E.Insts.CoreOpsArithMulEE.mul,
      mul_ok,add,inc,bind_ok]
    apply grow next w n j xs small size (by omega)
    rw [hnext,seen,hj,List.take_succ_eq_append_getElem fits,List.map_append,List.append_assoc]
    rfl
  · have done : xs.length ≤ i.val := by scalar_tac
    rw [spec_ok,seen,List.take_of_length_le done]
termination_by n.val - i.val
decreasing_by omega

theorem doubled (bs : Vec E) (w : E) (small : bs.val.length ≤ 16) :
    checked_fold.doubled bs w ⦃ out =>
      out.val.map scalar = extend (bs.val.map scalar) (scalar w) ⦄ := by
  apply spec_mono (grow bs w bs.len 0#usize bs.val small rfl (Nat.zero_le _) (by simp))
  intro out result
  simp [result,extend,List.map_map,Function.comp_def,times_scalar]

private theorem build_basis (ns : Slice (E × E)) (bs : Vec E) (x : E) (i : Usize)
    (rest : List (E × E)) (used : Point)
    (tail : ns.val.drop i.val = rest) (bound : used.length + rest.length ≤ 5)
    (known : bs.val.map scalar = table used) :
    checked_fold.monomials_loop ns bs x i ⦃ out =>
      out.val.map scalar = table (used ++ factors (normView rest) (scalar x)) ⦄ := by
  induction rest generalizing bs x i used with
  | nil =>
    have len := congrArg List.length tail
    rw [List.length_drop,List.length_nil] at len
    have done : ¬ i < ns.len := by scalar_tac
    rw [checked_fold.monomials_loop,ite_eq_right done,spec_ok]
    simpa only [normView,List.map_nil,factors,List.append_nil] using known
  | cons p rest ih =>
    obtain ⟨a,b⟩ := p
    obtain ⟨more,read,after⟩ := WhirPowers.element ns i _ _ tail
    rw [List.length_cons] at bound
    have small : bs.val.length ≤ 16 := by
      have len := congrArg List.length known
      rw [List.length_map,table_size] at len
      exact len.le.trans (Nat.pow_le_pow_right (by decide) (by omega : used.length ≤ 4))
    obtain ⟨next,call,hnext⟩ := TapeBufferReader.found (doubled bs (times x b) small)
    obtain ⟨j,inc,hj⟩ := TapeBufferReader.found
      (Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac))
    change j.val = i.val + 1 at hj
    rw [checked_fold.monomials_loop,ite_eq_left more]
    simp only [read,bind_ok,uncurry_apply_pair,field.E.Insts.CoreOpsArithAddEE.add,
      field.E.Insts.CoreOpsArithMulEE.mul,add_ok,mul_ok,inc,call]
    have recStep := ih next (times x (plus x a)) j (used ++ [mul (scalar x) (scalar b)])
      (by rw [hj,after]) (by simp; omega) (by rw [hnext,table_snoc,known,times_scalar])
    simpa only [List.append_assoc,List.cons_append,List.nil_append,normView,List.map_cons,
      factors,times_scalar,plus_eq] using recStep

theorem monomials (ns : Slice (E × E)) (q : U64) (n : Usize) (small : ns.val.length ≤ 5) :
    checked_fold.monomials ns q n ⦃ out =>
      out.val.map scalar = table (novel (normView ns.val) q.val) ⦄ := by
  let empty := Vec.with_capacity E n
  have zero : empty.val = [] := rfl
  obtain ⟨bs,push,hbs⟩ := TapeBufferReader.found
    (Vec.push_spec empty one (by rw [zero]; scalar_tac))
  simp only [checked_fold.monomials,field.E.ONE,bind_ok,← show empty = Vec.with_capacity E n from rfl,
    push,field.E.new,RustField.field.E.new]
  have result := build_basis ns bs ⟨q,0#u64,0#u64⟩ 0#usize ns.val [] rfl (by simpa using small)
    (by simp [hbs,zero,table,one_scalar])
  simpa only [factor_order,low,List.nil_append] using result

end Compact.Portable.WhirFold
