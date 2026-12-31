module
public import Quorum.Funs
public import FullQuorum

@[expose] public section
namespace RustFullQuorum
open Aeneas Aeneas.Std Result WP
open Compact.Full.Quorum
set_option maxRecDepth 2600
set_option maxHeartbeats 1800000

theorem found {α : Type} {x : Result α} {P : α → Prop} (h : spec x P) :
    ∃ a, x = ok a ∧ P a := by
  cases x using Result.cases with
  | ret a => exact ⟨a,rfl,(spec_ok _).mp h⟩
  | vis => simp at h
  | div => simp at h

theorem carry_value (x y carry : Bool) :
    carry.toNat ^^^ ((x.toNat ^^^ carry.toNat) * (y.toNat ^^^ carry.toNat)) =
      (carryBit x y carry).toNat := by
  cases x <;> cases y <;> cases carry <;> decide

theorem sum_value (x y carry : Bool) :
    (x.toNat ^^^ y.toNat) ^^^ carry.toNat = (sumBit x y carry).toNat := by
  cases x <;> cases y <;> cases carry <;> decide

theorem borrow_value (x y carry : Bool) :
    carry.toNat ^^^ (((1 ^^^ x.toNat) ^^^ carry.toNat) * (y.toNat ^^^ carry.toNat)) =
      (borrowBit x y carry).toNat := by
  cases x <;> cases y <;> cases carry <;> decide

theorem read_bit {n : Usize} (a : Array ops.W n) (xs : List Bool)
    (view : a.val = xs.map Bool.toNat) (i : Usize) (bound : i.val < xs.length) :
    Array.index_usize a i = ok (xs[i.val]'bound).toNat := by
  have index : i.val < n.val := by
    rw [←a.property,view,List.length_map]
    exact bound
  obtain ⟨value,call,equal⟩ := found (Array.index_usize_spec a i (by simpa using index))
  rw [call,equal]
  congr 1
  exact (List.getElem_of_eq view (by rw [view,List.length_map]; exact bound)).trans (List.getElem_map Bool.toNat)

theorem borrow_loop (b : ops.Builder) (yes no : Array ops.W 74#usize)
    (ys ns : List Bool) (yview : yes.val = ys.map Bool.toNat) (nview : no.val = ns.map Bool.toNat)
    (i : Usize) (carry : Bool) :
    quorum_loop1 b yes no carry.toNat i =
      ok (borrow ((false::ns).drop i.val) ((ys ++ [false]).drop i.val) carry).toNat := by
  have ny : ys.length = 74 := by simpa [yview] using yes.property
  have nn : ns.length = 74 := by simpa [nview] using no.property
  rw [quorum_loop1]
  split
  · rename_i inside
    have iv : i.val < 75 := inside
    have lx : i.val < (false :: ns).length := by simpa [nn] using iv
    have ly : i.val < (ys ++ [false]).length := by simpa [ny] using iv
    let x := (false :: ns)[i.val]'lx
    let y := (ys ++ [false])[i.val]'ly
    have xr : (if i = 0#usize then ops.Builder.zero b else do
        let j ← i - 1#usize
        Array.index_usize no j) = ok x.toNat := by
      by_cases zero : i = 0#usize
      · subst i
        rfl
      · have pos : 0 < i.val := by scalar_tac
        obtain ⟨j,sub,hj⟩ := found (Usize.sub_spec (x := i) (y := 1#usize) (by scalar_tac))
        have within : j.val < ns.length := by have := hj.1; simp [nn]; scalar_tac
        rw [ite_eq_right zero,sub,bind_ok,read_bit no ns nview j within]
        have index : j.val = i.val - 1 := hj.1
        cases h : i.val with
        | zero => omega
        | succ k =>
          have eql : j.val = k := by omega
          simp only [eql,x,h,List.getElem_cons_succ]
    have yr : (if i = 74#usize then ops.Builder.zero b else Array.index_usize yes i) =
        ok y.toNat := by
      by_cases endOfWord : i = 74#usize
      · subst i
        simp [y,ops.Builder.zero,List.getElem_append_right,ny]
      · have ne : i.val ≠ 74 := by scalar_tac
        have pos : i.val < ys.length := by omega
        rw [ite_eq_right endOfWord,read_bit yes ys yview i pos]
        simp [y,List.getElem_append_left,pos]
    rw [xr,bind_ok,yr,bind_ok]
    simp only [ops.Builder.one,ops.W.Insts.CoreOpsArithAddWW.add,
      ops.W.Insts.CoreOpsArithMulWW.mul,bind_ok,borrow_value]
    obtain ⟨j,plus,hj⟩ := found (Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac))
    have step : j.val = i.val + 1 := hj
    rw [plus,bind_ok,borrow_loop b yes no ys ns yview nview j (borrowBit x y carry)]
    rw [step,List.drop_eq_getElem_cons lx,List.drop_eq_getElem_cons ly]
    rfl
  · rename_i done
    have hx : (false::ns).length ≤ i.val := by simp [nn]; scalar_tac
    have hy : (ys ++ [false]).length ≤ i.val := by simp [ny]; scalar_tac
    rw [List.drop_eq_nil_of_le hx,List.drop_eq_nil_of_le hy]
    rfl
termination_by 75 - i.val
decreasing_by omega

end RustFullQuorum
