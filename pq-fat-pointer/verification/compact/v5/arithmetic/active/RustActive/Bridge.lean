module
public import RustActive.Funs
public import RustActive.Scan
@[expose] public section
namespace RustActive
open Aeneas Aeneas.Std Result ScalarBridge FlatProtocol
open field.gf2_64x3
noncomputable section

theorem mul_ok (a b : F192) :
    F192.Insts.CoreOpsArithMulF192F192.mul a b = ok (ofE (times (toE a) (toE b))) := by
  simp only [F192.Insts.CoreOpsArithMulF192F192.mul, RustXmm.mul_ok, bind_ok, RustXmm.fromY]
  let x : RustYmm.field.gf2_64x3.F192 := ⟨a.c0,a.c1,a.c2⟩
  let y : RustYmm.field.gf2_64x3.F192 := ⟨b.c0,b.c1,b.c2⟩
  exact congrArg (fun u => ok (ofE u)) (RustYmm.result_times x y)

theorem add_ok (a b : F192) :
    F192.Insts.CoreOpsArithAddF192F192.add a b = ok (ofE (plus (toE a) (toE b))) := by
  simp only [F192.Insts.CoreOpsArithAddF192F192.add, lift, bind_ok, ofE, plus, toE]

theorem inverse (x : E) : toE (ofE x) = x := rfl
theorem one_eq : toE F192.ONE = one := by unfold F192.ONE; rfl
theorem zero_eq : toE F192.ZERO = zero := by unfold F192.ZERO; rfl

theorem mask (x : Std.Usize) : x &&& 1#usize = 0#usize ↔ x.val % 2 = 0 := by
  have h : (x &&& 1#usize).val = x.val % 2 := by
    rw [UScalar.val_and, show (1#usize : Std.Usize).val = 1 by rfl, Nat.and_one_is_mod]
  exact ⟨fun hx => by rw [← h, hx]; rfl, fun hx => UScalar.eq_of_val_eq (h.trans hx)⟩

theorem loop_ok (point : Slice F192) (n : Std.Usize)
    (h : point.val.length < System.Platform.numBits) (v : F192) (i : Std.Usize) :
    active_weight_loop point n v i =
      ok (ofE (scan ((point.val.drop i.val).map toE) (n.val >>> i.val) (toE v))) := by
  rw [active_weight_loop]
  by_cases hi : i.val < point.val.length
  · have lt : i < point.len := by
      change i.val < point.len.val
      rw [Slice.len_val]
      exact hi
    obtain ⟨x,hx,xeq⟩ := RustYmm.of_spec (Slice.index_usize_spec point i hi)
    obtain ⟨q,hq,qeq,_⟩ := RustYmm.of_spec (UScalar.ShiftRight_spec n i (lt_trans hi h))
    have bound : i.val + (1#usize : Std.Usize).val ≤ UScalar.max .Usize := by scalar_tac
    obtain ⟨j,hj,jeq⟩ := RustYmm.of_spec (UScalar.add_spec bound)
    change j.val = i.val + 1 at jeq
    have ih (w : F192) := loop_ok point n h w j
    simp only [ite_eq_left lt, hx, bind_ok, hq, lift, mask, qeq, add_ok, mul_ok, inverse, one_eq,
      hj, List.drop_eq_getElem_cons hi, List.map_cons, scan, advance]
    split <;> simp only [bind_ok, ih, inverse, jeq, Nat.shiftRight_succ, xeq]
  · have ge : ¬i < point.len := by
      change ¬i.val < point.len.val
      rw [Slice.len_val]
      exact hi
    simp only [ite_eq_right ge, List.drop_eq_nil_of_le (Nat.le_of_not_lt hi), List.map_nil, scan]
    rfl
termination_by point.val.length - i.val
decreasing_by omega

theorem active_ok (point : Slice F192) (n : Std.Usize)
    (h : point.val.length < System.Platform.numBits) (hn : n.val ≤ 2^point.val.length) :
    active_weight point n = ok (ofE (prefixWeight (point.val.map toE) n.val)) := by
  have hi : point.len.val < System.Platform.numBits := by rw [Slice.len_val]; exact h
  obtain ⟨d,hd,dval,_⟩ := RustYmm.of_spec (Usize.ShiftLeft_spec 1#usize point.len hi)
  have exact_size : d.val = 2^point.val.length := by
    rw [dval, show (1#usize : Std.Usize).val = 1 by rfl, Nat.shiftLeft_eq, Nat.one_mul,
        Usize.size, Usize.numBits, UScalarTy.Usize_numBits_eq, Nat.mod_eq_of_lt
          (Nat.pow_lt_pow_right (by decide) hi)]
    rw [Slice.len_val]
  have eq : n = d ↔ n.val = 2^point.val.length :=
    ⟨fun he => by rw [he, exact_size],fun he => UScalar.eq_of_val_eq (he.trans exact_size.symm)⟩
  have sz : n.val ≤ 2^(point.val.map toE).length := by simpa using hn
  rw [← active_sum _ _ sz]
  simp only [active_weight,hd,bind_ok,eq,loop_ok _ _ h,zero_eq,List.length_map,
    show (0#usize : Std.Usize).val = 0 by rfl, Nat.shiftRight_zero, List.drop_zero]
  split
  · unfold F192.ONE
    rfl
  · rfl

theorem active_correct (point : Slice F192) (n : Std.Usize)
    (h : point.val.length < System.Platform.numBits) (hn : n.val ≤ 2^point.val.length) :
    ∃ v, active_weight point n = ok v ∧
      scalar (toE v) = Algebra.sum ((List.range n.val).map
        (Algebra.atIndex (point.val.map (scalar ∘ toE)))) := by
  refine ⟨_,active_ok point n h hn,?_⟩
  rw [inverse, prefix_eq, List.map_map]
end
end RustActive
