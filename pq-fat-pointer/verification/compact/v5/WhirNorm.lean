module
import all TapeBufferReader
import all WhirPowers
public import WhirResidual

/-! The residual evaluator constructs the independent normalizer list,
    including its exact 64-step inverse computation.  This is equality
    with the specified computation, with no inverse-law premise. -/
@[expose] public section
namespace Compact.Portable.WhirFold
open Aeneas Aeneas.Std Result WP alloc.vec ScalarBridge RustCheckedFold
open FlatProtocol FlatProtocol.Algebra
set_option maxHeartbeats 1700000
set_option maxRecDepth 2000

def normView (ns : List (E × E)) := ns.map fun p => (scalar p.1,scalar p.2)

private theorem invert (root x : E) (i : Usize) (n : Nat) (left : i.val + n = 64) :
    checked_fold.inverse_loop one root x i ⦃ y => scalar y =
      (List.range' i.val n).foldl (fun a j => mul (mul a a) (if j = 63 then 1 else scalar root))
        (scalar x) ⦄ := by
  induction n generalizing x i with
  | zero =>
    have done : ¬ i < 64#usize := by scalar_tac
    rw [checked_fold.inverse_loop,ite_eq_right done,spec_ok]
    rfl
  | succ n ih =>
    have more : i < 64#usize := by scalar_tac
    obtain ⟨j,inc,hj⟩ := TapeBufferReader.found
      (Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac))
    change j.val = i.val + 1 at hj
    have last : i = 63#usize ↔ i.val = 63 := by constructor <;> intro <;> scalar_tac
    rw [checked_fold.inverse_loop,ite_eq_left more,List.range'_succ,List.foldl_cons]
    by_cases h : i.val = 63
    · simp only [last,h,ite_true,field.E.Insts.CoreOpsArithMulEE.mul,mul_ok,inc,bind_ok]
      simpa only [hj,h,times_scalar,one_scalar] using
        ih (times (times x x) one) j (by omega)
    · simp only [last,h,ite_false,field.E.Insts.CoreOpsArithMulEE.mul,mul_ok,inc,bind_ok]
      simpa only [hj,times_scalar] using ih (times (times x x) root) j (by omega)

theorem inverse (root : E) :
    checked_fold.inverse root ⦃ y => scalar y = Algebra.inverse (scalar root) ⦄ := by
  simp only [checked_fold.inverse,field.E.ONE,bind_ok,Algebra.inverse,List.range_eq_range']
  exact invert root one 0#usize 64 rfl

def rootAt (ns : List (Scalar × Scalar)) (x : Scalar) :=
  ns.foldl (fun z r => mul z (z ^^^ r.1)) x

private theorem sweep (ns : Slice (E × E)) (x : E) (i : Usize) (rest : List (E × E))
    (tail : ns.val.drop i.val = rest) :
    checked_fold.root_at_loop ns x i ⦃ y => scalar y = rootAt (normView rest) (scalar x) ⦄ := by
  induction rest generalizing x i with
  | nil =>
    have len := congrArg List.length tail
    rw [List.length_drop,List.length_nil] at len
    have done : ¬ i < ns.len := by scalar_tac
    rw [checked_fold.root_at_loop,ite_eq_right done,spec_ok]
    rfl
  | cons p rest ih =>
    obtain ⟨a,b⟩ := p
    obtain ⟨more,read,after⟩ := WhirPowers.element ns i _ _ tail
    obtain ⟨j,inc,hj⟩ := TapeBufferReader.found
      (Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac))
    change j.val = i.val + 1 at hj
    rw [checked_fold.root_at_loop,ite_eq_left more]
    simp only [read,bind_ok,uncurry_apply_pair,field.E.Insts.CoreOpsArithAddEE.add,
      field.E.Insts.CoreOpsArithMulEE.mul,add_ok,mul_ok,inc]
    simpa only [rootAt,normView,List.map_cons,List.foldl_cons,plus_eq,times_scalar] using
      ih (times x (plus x a)) j (by rw [hj,after])

theorem low (w : U64) : scalar ⟨w,0#u64,0#u64⟩ = w.val := by
  change w.val ^^^ (0 <<< 64) ^^^ (0 <<< 128) = w.val
  simp

theorem root_at (ns : Slice (E × E)) (i : Usize) (bound : i.val < 64) :
    checked_fold.root_at ns i ⦃ y => scalar y = rootAt (normView ns.val) (2^i.val) ⦄ := by
  obtain ⟨w,run,h⟩ := TapeBufferReader.found (U64.ShiftLeft_spec 1#u64 i bound)
  have eq : w.val = 2^i.val := by
    rw [h.1,Nat.shiftLeft_eq,U64.size,U64.numBits,UScalarTy.U64_numBits_eq]
    change 1 * 2^i.val % 2^64 = _
    rw [Nat.one_mul,Nat.mod_eq_of_lt (Nat.pow_lt_pow_right (by decide) bound)]
  simp only [checked_fold.root_at,run,bind_ok,field.E.new,RustField.field.E.new]
  simpa only [low,eq] using sweep ns ⟨w,0#u64,0#u64⟩ 0#usize ns.val rfl

theorem norm_succ (n : Nat) :
    normalizers (n+1) = normalizers n ++
      [(rootAt (normalizers n) (2^n),Algebra.inverse (rootAt (normalizers n) (2^n)))] := by
  simp [normalizers,List.range_succ,List.foldl_append,rootAt,List.foldl_map]

private theorem build (mu i : Usize) (ns : Vec (E × E)) (bound : mu.val ≤ 5) (index : i.val ≤ mu.val)
    (size : ns.val.length = i.val) (shape : normView ns.val = normalizers i.val) :
    checked_fold.normalizers_loop mu ns i ⦃ out =>
      out.val.length = mu.val ∧ normView out.val = normalizers mu.val ⦄ := by
  rw [checked_fold.normalizers_loop]
  split
  · have less : i.val < mu.val := by scalar_tac
    obtain ⟨x,rx,hx⟩ := TapeBufferReader.found (root_at ns.deref i (by omega))
    simp only [Vec.deref,Slice.from_val,shape] at hx
    obtain ⟨y,ry,hy⟩ := TapeBufferReader.found (inverse x)
    obtain ⟨next,add,hnext⟩ := TapeBufferReader.found
      (Vec.push_spec ns (x,y) (by rw [size]; scalar_tac))
    obtain ⟨j,inc,hj⟩ := TapeBufferReader.found
      (Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac))
    change j.val = i.val + 1 at hj
    simp only [rx,ry,add,inc,bind_ok]
    apply build mu j next bound (by omega)
    · simp [hnext,size,hj]
    · rw [hnext,hj,norm_succ]
      simp only [normView,List.map_append,List.map_cons,List.map_nil,hy,hx]
      rw [show (ns.val.map fun p => (scalar p.1,scalar p.2)) = normalizers i.val from shape]
  · have done : i.val = mu.val := by scalar_tac
    exact (spec_ok _).mpr (by rw [←done];exact ⟨size,shape⟩)
termination_by mu.val - i.val
decreasing_by omega

theorem norms (mu : Usize) (bound : mu.val ≤ 5) :
    checked_fold.normalizers mu ⦃ out =>
      out.val.length = mu.val ∧ normView out.val = normalizers mu.val ⦄ :=
  build mu 0#usize _ bound (Nat.zero_le _) rfl rfl

end Compact.Portable.WhirFold
