module
public import FlatTranspose.NativeBase
@[expose] public section
namespace FlatTranspose
open ScalarBridge FlatProtocol Aeneas Aeneas.Std Result
noncomputable section

theorem ymm2 (a b c : E) :
    RustYmm.field.gf2_64x3.mul2 (Std.Array.make 2#usize [toY a,toY a])
      (Std.Array.make 2#usize [toY b,toY c]) =
      ok (Std.Array.make 2#usize [toY (a*b),toY (a*c)]) := by
  exact (RustYmm.mul2_correct (toY a) (toY a) (toY b) (toY c)).trans
    (congrArg₂ (fun x y : RustYmm.field.gf2_64x3.F192 =>
      ok (Std.Array.make 2#usize [x,y])) (yresult a b) (yresult a c))

theorem neon2 (a b c : E) :
    RustNeon.field.gf2_64x3.mul2 (Std.Array.make 2#usize [toN a,toN a])
      (Std.Array.make 2#usize [toN b,toN c]) =
      ok (Std.Array.make 2#usize [toN (a*b),toN (a*c)]) := by
  exact (RustNeon.mul2_correct (toN a) (toN a) (toN b) (toN c)).trans
    (congrArg₂ (fun x y : RustNeon.field.gf2_64x3.F192 =>
      ok (Std.Array.make 2#usize [x,y])) (nresult a b) (nresult a c))

def PairFormula (pair : E → E → E → E → E → Prop) (single : E → E → E → Prop)
    (eq : Nat → E) (rho beta : E) (i : Nat) : Prop :=
  let g := gkrWeight eq rho beta i
  pair (eq i) (rho^i) beta g.x g.y ∧ single beta beta (beta*beta) ∧ single g.x (beta*beta) g.z

theorem dispatch (pair : E → E → E → E → E → Prop) (single : E → E → E → Prop)
    (hp : ∀ a b c, pair a b c (a*b) (a*c)) (hs : ∀ a b, single a b (a*b))
    (eq : Nat → E) (rho beta : E) (i : Nat) :
    PairFormula pair single eq rho beta i :=
  ⟨hp (eq i) (rho^i) beta, hs beta beta, hs (eq i * rho^i) (beta*beta)⟩

def xPair (a b c u v : E) : Prop :=
  RustYmm.field.gf2_64x3.mul2 (Std.Array.make 2#usize [toY a,toY a])
    (Std.Array.make 2#usize [toY b,toY c]) =
    ok (Std.Array.make 2#usize [toY u,toY v])
def xSingle (a b c : E) : Prop :=
  RustXmm.mul (RustMixed.toX a) (RustMixed.toX b) = ok (RustMixed.toX c)
def nPair (a b c u v : E) : Prop :=
  RustNeon.field.gf2_64x3.mul2 (Std.Array.make 2#usize [toN a,toN a])
    (Std.Array.make 2#usize [toN b,toN c]) =
    ok (Std.Array.make 2#usize [toN u,toN v])
def nSingle (a b c : E) : Prop :=
  RustNeon.mul (toN a) (toN b) = ok (toN c)

theorem x86_weight (eq : Nat → E) (rho beta : E) (i : Nat) :
    PairFormula xPair xSingle eq rho beta i :=
  dispatch xPair xSingle ymm2 xmul eq rho beta i

theorem apple_weight (eq : Nat → E) (rho beta : E) (i : Nat) :
    PairFormula nPair nSingle eq rho beta i :=
  dispatch nPair nSingle neon2 nmul eq rho beta i

theorem actual_claim (rho beta active x y z lo hi : E) (p mem : List E) (hp : p.length = 14) :
    scalar (active * (wiring (basis p) (basis mem) rho beta).2 + x +
      beta * (y + beta * (z + beta * (lo + beta * hi)))) =
      (Algebra.mul (scalar active)
        (Algebra.gateMap (scalar rho) (p.map scalar) (mem.map scalar) (scalar beta) #[] 1)
      ^^^ Algebra.poly [scalar x,scalar y,scalar z,scalar lo,scalar hi] (scalar beta)) := by
  have h (bias : E) :
      scalar (active * bias + x + beta * (y + beta * (z + beta * (lo + beta * hi)))) =
      (Algebra.mul (scalar active) (scalar bias) ^^^
        Algebra.poly [scalar x,scalar y,scalar z,scalar lo,scalar hi] (scalar beta)) := by
    rw [add_assoc, start_scalar]
  exact (h _).trans (congrArg (fun c => Algebra.mul (scalar active) c ^^^
      Algebra.poly [scalar x,scalar y,scalar z,scalar lo,scalar hi] (scalar beta))
    (exact_bias rho beta p mem hp).symm)

end
end FlatTranspose
