module
public import FlatTranspose.NativeBase
@[expose] public section
namespace FlatTranspose
open ScalarBridge FlatProtocol Aeneas Aeneas.Std Result Finset
noncomputable section

abbrev Words := List U64

def flat (u : Deferred.Acc) := Deferred.flatten (RustMixed.coeffs u)

def xwide (x y : E) : Result Words := do
  let u ← RustXmm.field.gf2_64x3.F192.mul_unreduced (RustMixed.toX x) (RustMixed.toX y)
  ok (Deferred.flatten u.coeffs)

def awide (x y : E) : Result Words := do
  let u ← RustArm.wide (RustArm.fromE x) (RustArm.fromE y)
  ok (Deferred.flatten u.coeffs)

def xacc (x y : E) := RustMixed.wide (RustMixed.toX x) (RustMixed.toX y)
def aacc (x y : E) := RustArm.mac (RustArm.fromE x) (RustArm.fromE y)

theorem xwide_ok (x y : E) : xwide x y = ok (flat (xacc x y)) := by
  simp only [xwide, RustMixed.wide_ok, bind_ok, flat, xacc]

theorem awide_ok (x y : E) : awide x y = ok (flat (aacc x y)) := by
  simp only [awide, RustArm.wide_ok, bind_ok, flat, aacc]

theorem xfinish (x y : E) : Deferred.finish (xacc x y) = x*y := by
  apply scalar_inj
  exact (RustYmm.result_eq (toY x) (toY y)).trans (s_mul x y).symm

theorem afinish (x y : E) : Deferred.finish (aacc x y) = x*y := by
  apply scalar_inj
  exact (RustNeon.result_eq (toN x) (toN y)).trans (s_mul x y).symm

/-- The unreduced accumulator stays six words for the entire slice. -/
def blockLoop (wide : E → E → Result Words) (x y : Nat → E) : Nat → Result Words
  | 0 => ok (List.replicate 6 0#u64)
  | n+1 => do
    let acc ← blockLoop wide x y n
    let pair ← wide (x n) (y n)
    ok (Deferred.xorWords acc pair)

theorem block_ok (wide : E → E → Result Words) (acc : E → E → Deferred.Acc)
    (hw : ∀ a b, wide a b = ok (flat (acc a b)))
    (hf : ∀ a b, Deferred.finish (acc a b) = a*b) (x y : Nat → E) (n : Nat) :
    ∃ u, blockLoop wide x y n = ok (flat u) ∧
       Deferred.finish u = ∑ j ∈ range n, x j * y j := by
  induction n with
  | zero =>
    rw [sum_range_zero]
    exact ⟨Deferred.zero,rfl,Deferred.finish_zero⟩
  | succ n ih =>
    obtain ⟨u,hu,hd⟩ := ih
    refine ⟨Deferred.merge u (acc (x n) (y n)),?_,?_⟩
    · simp only [blockLoop, hu, bind_ok, hw, flat, Deferred.xorWords, Deferred.merge_flatten]
    · rw [Deferred.finish_merge, hd, hf, sum_range_succ]
      rfl

theorem x86_block (c slices : Nat → E) (b : Nat) :
    ∃ u, blockLoop xwide (fun j => c (64*b+j)) slices 64 = ok (flat u) ∧
      RustXmm.field.gf2_64x3.F192Unreduced.reduce ⟨RustMixed.coeffs u⟩ =
        ok (RustMixed.toX (∑ j ∈ range 64, c (64*b+j)*slices j)) := by
  obtain ⟨u,hu,hd⟩ := block_ok xwide xacc xwide_ok xfinish (fun j => c (64*b+j)) slices 64
  refine ⟨u,hu,?_⟩
  rw [RustMixed.reduce_ok,hd]

theorem apple_block (c slices : Nat → E) (b : Nat) :
    ∃ u, blockLoop awide (fun j => c (64*b+j)) slices 64 = ok (flat u) ∧
      RustArm.reduce ⟨RustMixed.coeffs u⟩ =
        ok (RustArm.fromE (∑ j ∈ range 64, c (64*b+j)*slices j)) := by
  obtain ⟨u,hu,hd⟩ := block_ok awide aacc awide_ok afinish (fun j => c (64*b+j)) slices 64
  refine ⟨u,hu,?_⟩
  rw [RustArm.reduce_ok,hd]

end
end FlatTranspose
