module
public import Reduction.Funs
@[expose] public section
namespace RustReduction
open Aeneas Aeneas.Std Aeneas.Std.WP Result
open FlatProtocol ScalarBridge

def value (x : ops.F192) := scalar (RustWide.toE x)

theorem value_injective {x y : ops.F192} (h : value x = value y) : x = y := by
  have h' := congrArg ofScalar h
  simp only [value, ofScalar_scalar] at h'
  have h'' := congrArg RustWide.ofE h'
  cases x
  cases y
  exact h''

theorem equal (x y : ops.F192) :
    ops.F192.Insts.CoreCmpPartialEqF192.eq x y = ok (decide (value x = value y)) := by
  unfold ops.F192.Insts.CoreCmpPartialEqF192.eq
  congr 1
  apply Bool.eq_iff_iff.mpr
  simp only [decide_eq_true_eq]
  constructor
  · rintro ⟨h0,h1,h2⟩
    cases x
    cases y
    simp_all
  · intro h
    cases value_injective h
    simp

private theorem plus_comm (x y : E) : plus x y = plus y x := by
  have h : scalar (plus x y) = scalar (plus y x) := by
    rw [plus_eq, plus_eq, Nat.xor_comm]
  simpa only [ofScalar_scalar] using congrArg ofScalar h

def roundEquation (c0 c1 c2 selector : Scalar) :=
  c0 ^^^ Algebra.mul selector (c1 ^^^ c2)

theorem round_checked (s : Reduction) (a : Array ops.F192 3#usize)
    (t : ops.F192) (hi : s.point.val.length < s.selector.val.length)
    (room : s.point.val.length + 1 ≤ Usize.max) :
    WP.spec (reduce_round s a t) fun (decision,out) =>
      let r := s.selector.val[s.point.val.length]
      if value s.claim = roundEquation (value a.val[0]) (value a.val[1]) (value a.val[2]) (value r) then
        decision = core.result.Result.Ok () ∧
        out.point.val = s.point.val ++ [t] ∧ out.weights = s.weights ∧
        out.selector = s.selector ∧ value out.claim = Algebra.poly [value a.val[0], value a.val[1], value a.val[2]] (value t)
      else decision = core.result.Result.Err () ∧ out = s := by
  unfold reduce_round Reduction.round
  have ix : (alloc.vec.Vec.len s.point).val < s.selector.val.length := by
    simpa only [alloc.vec.Vec.len_val] using hi
  apply spec_bind (alloc.vec.Vec.index_usize_spec s.selector _ ix)
  intro r hr
  apply spec_bind (Array.index_usize_spec a 0#usize (by scalar_tac))
  intro c0 h0
  apply spec_bind (Array.index_usize_spec a 1#usize (by scalar_tac))
  intro c1 h1
  apply spec_bind (Array.index_usize_spec a 2#usize (by scalar_tac))
  intro c2 h2
  obtain ⟨v, hv, hvs⟩ := RustWide.add_correct c1 c2
  obtain ⟨w, hw, hws⟩ := RustWide.mul_correct r v
  obtain ⟨q, hq, hqs⟩ := RustWide.add_correct c0 w
  change WP.spec (do
     let _ ← RustWide.add c1 c2
     let _ ← RustWide.mul r _
     let _ ← RustWide.add c0 _
     let _ ← _
     _) _
  rw [hv, bind_ok, hw, bind_ok, hq, bind_ok, equal, bind_ok]
  have eqr : value q =
      roundEquation (value a.val[0]) (value a.val[1]) (value a.val[2])
        (value s.selector.val[s.point.val.length]) := by
    simp only [roundEquation, value, hqs, hws, hvs, hr, h0, h1, h2, alloc.vec.Vec.len_val]
    rfl
  rw [eqr]
  simp only [decide_eq_true_eq]
  split
  · rename_i good
    obtain ⟨p2, hp2, vp2⟩ := RustWide.mul_correct c2 t
    obtain ⟨a1, ha1, va1⟩ := RustWide.add_correct p2 c1
    obtain ⟨p1, hp1, vp1⟩ := RustWide.mul_correct a1 t
    obtain ⟨a0, ha0, va0⟩ := RustWide.add_correct p1 c0
    change WP.spec (do
      let _ ← RustWide.mul c2 t
      let _ ← RustWide.add _ c1
      let _ ← RustWide.mul _ t
      let _ ← RustWide.add _ c0
      _) _
    rw [hp2, bind_ok, ha1, bind_ok, hp1, bind_ok, ha0, bind_ok]
    have eval : value a0 = Algebra.poly [value c0, value c1, value c2] (value t) := by
      unfold value
      rw [va0, vp1, va1, vp2]
      simp only [← times_scalar]
      rw [times_comm (RustWide.toE c2) (RustWide.toE t), ← plus_eq,
          ← times_scalar, times_comm _ (RustWide.toE t), ← plus_eq, plus_comm]
      rw [plus_comm (times (RustWide.toE t) (RustWide.toE c2))]
      exact poly3 _ _ _ _
    apply spec_bind (alloc.vec.Vec.push_spec s.point t (by omega))
    intro point hp
    simp only [spec_ok]
    split
    · exact ⟨trivial, hp, trivial, trivial, by rw [h0, h1, h2] at eval; exact eval⟩
    · contradiction
  · rename_i bad
    rw [spec_ok]
    split
    · contradiction
    · exact ⟨rfl, rfl⟩

end RustReduction
