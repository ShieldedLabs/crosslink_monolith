module
public import RustMixed.Bridge
public import RustArm.Bridge
@[expose] public section
namespace Deferred
open Aeneas Aeneas.Std Result ScalarBridge FlatProtocol
noncomputable section

def flatten (c : Std.Array (Std.Array U64 2#usize) 3#usize) : List U64 :=
  c.val.flatMap fun x => x.val

def lo (x : U128) : U64 := ⟨x.bv.setWidth 64⟩
def hi (x : U128) : U64 := ⟨(x.bv >>> 64).setWidth 64⟩

theorem coefficients_flatten (x : Acc) :
    flatten (RustMixed.coeffs x) =
      [lo x.1,hi x.1,lo x.2.1,hi x.2.1,lo x.2.2,hi x.2.2] := by
  simp [flatten,RustMixed.coeffs,RustXmm.pack,RustXmm.pair64,Std.Array.make,lo,hi]

theorem merge_flatten (x y : Acc) :
    List.zipWith (· ^^^ ·) (flatten (RustMixed.coeffs x)) (flatten (RustMixed.coeffs y)) =
    flatten (RustMixed.coeffs (merge x y)) := by
  have l (a b : U128) : lo (a ^^^ b) = (lo a ^^^ lo b) := by
    simp only [lo, UScalar.bv_xor, BitVec.setWidth_xor]
    rfl
  have h (a b : U128) : hi (a ^^^ b) = (hi a ^^^ hi b) := by
    simp only [hi, UScalar.bv_xor, BitVec.setWidth_xor, BitVec.ushiftRight_xor_distrib]
    rfl
  simp only [coefficients_flatten, merge, l, h]
  rfl

def xorWords (x y : List U64) := List.zipWith (· ^^^ ·) x y

theorem fold_flatten (xs : List Acc) (start : Acc) :
    (xs.map (flatten ∘ RustMixed.coeffs)).foldl xorWords (flatten (RustMixed.coeffs start)) =
    flatten (RustMixed.coeffs (xs.foldl merge start)) := by
  induction xs generalizing start with
  | nil => rfl
  | cons x xs ih =>
    rw [List.map_cons,List.foldl_cons,List.foldl_cons,Function.comp_apply,xorWords,merge_flatten,ih]

theorem x86_dot (xs ys : List RustMixed.X) :
    ∃ u r,
      ((List.zipWith RustMixed.wide xs ys).map (flatten ∘ RustMixed.coeffs)).foldl xorWords
        (List.replicate 6 0#u64) = flatten (RustMixed.coeffs u) ∧
      RustXmm.field.gf2_64x3.F192Unreduced.reduce ⟨RustMixed.coeffs u⟩ = ok r ∧
      scalar (RustXmm.toE r) =
        Algebra.dot (xs.map (scalar ∘ RustXmm.toE)) (ys.map (scalar ∘ RustXmm.toE)) := by
  refine ⟨_,_, ?_,RustMixed.reduce_ok _, RustMixed.dot_correct xs ys⟩
  exact fold_flatten (List.zipWith RustMixed.wide xs ys) zero

theorem arm_dot (xs ys : List RustArm.field.gf2_64x3.F192) :
    ∃ u r,
      ((List.zipWith RustArm.mac xs ys).map (flatten ∘ RustMixed.coeffs)).foldl xorWords
        (List.replicate 6 0#u64) = flatten (RustMixed.coeffs u) ∧
      RustArm.reduce ⟨RustMixed.coeffs u⟩ = ok r ∧
      scalar (RustArm.toE r) =
        Algebra.dot (xs.map (scalar ∘ RustArm.toE)) (ys.map (scalar ∘ RustArm.toE)) := by
  refine ⟨_,_, ?_,RustArm.reduce_ok _, RustArm.dot_correct xs ys⟩
  exact fold_flatten (List.zipWith RustArm.mac xs ys) zero
end
end Deferred
