module
public import FlatTranspose.Concrete
public import RustField.EqTable
@[expose] public section

namespace FlatTranspose
open ScalarBridge Finset FlatProtocol
noncomputable section

/-- This is the polynomial generator (2,0,0), distinct from 1+1. -/
def gen : E := ofScalar 2

def gkrWeight (eq : Nat → E) (rho beta : E) (i : Nat) : Triple :=
  let x := eq i * rho^i
  ⟨x, eq i * beta, x * (beta*beta)⟩

theorem gate_weight (eq : Nat → E) (rho beta : E) (i : Nat) (g : Triple) :
    product (gkrWeight eq rho beta i) g =
      eq i * (rho^i * (g.x + beta*beta*g.z) + beta*g.y) := by
  simp only [product, gkrWeight, mul_add, mul_assoc]
  ac_rfl

def limbBase (mem : Nat → E) (beta : E) (i : Nat) : E :=
  let first := mem (i/2) * (beta*beta) * beta
  if i%2 = 0 then first else first * beta

def memWeights (mem : Nat → E) (beta : E) (i : Nat) : E :=
  if i < 1152 then limbBase mem beta (i/64) * gen^(i%64) else 0

def limbValue (row : Nat → E) (i : Nat) : E :=
  ∑ j ∈ range 64, gen^j * row (64*i+j)

def memoryCost (mem : Nat → E) (beta : E) (row : Nat → E) : E :=
  ∑ i ∈ range 18, mem (i/2) * ((beta*beta) * beta * (if i%2=0 then 1 else beta)) *
    limbValue row i

theorem chunks (f : Nat → E) (n : Nat) :
    (∑ i ∈ range (n*64), f i) = ∑ i ∈ range n, ∑ j ∈ range 64, f (64*i+j) := by
  induction n with
  | zero => simp
  | succ n ih =>
    rw [Nat.succ_mul, sum_range_add, ih, sum_range_succ _ n, Nat.mul_comm n]

theorem mem_sum (mem : Nat → E) (beta : E) (row : Nat → E) :
    evaluate (memWeights mem beta) row = memoryCost mem beta row := by
  unfold evaluate
  rw [show 16384 = 1152+15232 by rfl, sum_range_add]
  have h : (∑ i ∈ range 15232, memWeights mem beta (1152+i) * row (1152+i)) = 0 := by
    apply sum_eq_zero
    intro i _
    simp [memWeights]
  rw [h, add_zero, show 1152 = 18*64 by rfl, chunks, memoryCost]
  apply sum_congr rfl
  intro i hi
  rw [limbValue, mul_sum]
  apply sum_congr rfl
  intro j hj
  have hi' := mem_range.mp hi
  have hj' := mem_range.mp hj
  rw [memWeights, ite_eq_left (show 64*i+j<1152 by omega), show (64*i+j)/64=i by omega,
    show (64*i+j)%64=j by omega, limbBase]
  split <;> simp only [mul_one, mul_assoc]

def wiring (eq mem : Nat → E) (rho beta : E) : (Nat → E) × E :=
  let adj := transpose tape state (gkrWeight eq rho beta)
  (fun i => flatten adj i + memWeights mem beta i, constant adj)

/-- Forward circuit and memory polynomial evaluated on the row and
selector supplied to the verifier. -/
def gateMap (eq mem : Nat → E) (rho beta : E) (row : Nat → E) (active : E) : E :=
  forward tape state (gkrWeight eq rho beta) row active + memoryCost mem beta row

theorem eval_add (a b row : Nat → E) :
    evaluate (fun i => a i + b i) row = evaluate a row + evaluate b row := by
  simp only [evaluate, add_mul, sum_add_distrib]

theorem wiring_correct (eq mem : Nat → E) (rho beta : E) (row : Nat → E) (active : E) :
    let w := wiring eq mem rho beta
    evaluate w.1 row + active * w.2 = gateMap eq mem rho beta row active := by
  dsimp only [wiring, gateMap]
  rw [eval_add, ← native_transpose, ← mem_sum]
  exact add_right_comm _ _ _

theorem bias_correct (eq mem : Nat → E) (rho beta : E) :
    (wiring eq mem rho beta).2 = gateMap eq mem rho beta (fun _ => 0) 1 := by
  rw [← wiring_correct]
  simp [evaluate]

def checkValue (coeff point slices : Nat → E) : E :=
  ∑ b ∈ range 256, point b * ∑ j ∈ range 64, coeff (64*b+j) * slices j

def expanded (point slices : Nat → E) (i : Nat) : E := point (i/64) * slices (i%64)

theorem check_correct (eq mem point slices : Nat → E) (rho beta : E) :
    checkValue (wiring eq mem rho beta).1 point slices =
      gateMap eq mem rho beta (expanded point slices) 0 := by
  rw [← wiring_correct, zero_mul, add_zero, evaluate, show 16384 = 256*64 by rfl, chunks, checkValue]
  apply sum_congr rfl
  intro b hb
  rw [mul_sum]
  apply sum_congr rfl
  intro j hj
  have h := mem_range.mp hj
  rw [expanded, show (64*b+j)/64=b by omega, show (64*b+j)%64=j by omega]
  ac_rfl

end
end FlatTranspose
