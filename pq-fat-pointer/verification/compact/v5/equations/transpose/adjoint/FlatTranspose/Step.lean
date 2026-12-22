module
public import FlatTranspose.Scatter
@[expose] public section

namespace FlatTranspose
open ScalarBridge Finset
noncomputable section

structure Triple where
  x : E
  y : E
  z : E

abbrev Weights := Nat → Triple

inductive Op where
  | add (a b num : Nat)
  | mix (a b rot : Nat)
  deriving DecidableEq

def Op.bounded (n : Nat) : Op → Bool
  | .mix a b rot => a < n && b < n && rot < 32
  | .add a b num => a < n && b < n && 36 + num < n && num < 336

def cin (v : Store) (c j : Nat) : E := if j > 0 then v c (j-1) else 0

def out (v : Store) (j : Nat) : Op → E
  | .mix a b rot => v a ((j+rot)%32) + v b ((j+rot)%32)
  | .add a b num => v a j + cin v (36+num) j + v b j

def product (w g : Triple) : E := w.x * g.x + w.y * g.y + w.z * g.z

def gateCost (v : Store) (weights : Weights) (j : Nat) : Op → E
  | .mix .. => 0
  | .add a b num =>
    let c := 36+num
    let prev := cin v c j
    product (weights (32*num+j)) ⟨v a j + prev, v b j + prev, prev + v c j⟩

/-- One bit of the reverse loop, including the collision between a
carry-out and the next bit's carry-in. The output row was copied before
any updates. -/
def scatter (weights : Weights) (op : Op) (w : E) (j : Nat) (adj : Store) : Store :=
  match op with
  | .mix a b rot =>
    let bit := (j+rot) &&& 31
    incr (incr adj a bit w) b bit w
  | .add a b num =>
    let c := 36+num
    let t := weights (32*num+j)
    let s := incr (incr (incr adj a j (w+t.x)) b j (w+t.y)) c j t.z
    if j > 0 then incr s c (j-1) (w+t.x+t.y+t.z) else s

theorem dot_scatter (v adj : Store) (weights : Weights) (op : Op) (w : E)
    (n j : Nat) (hj : j < 32) (h : op.bounded n) :
    dot n (scatter weights op w j adj) v =
      dot n adj v + (w * out v j op + gateCost v weights j op) := by
  cases op with
  | mix a b rot =>
    simp only [Op.bounded, Bool.and_eq_true, decide_eq_true_eq] at h
    have hm : (j+rot) &&& 31 = (j+rot)%32 := Nat.and_two_pow_sub_one_eq_mod _ 5
    have hl : (j+rot)%32 < 32 := Nat.mod_lt _ (by decide)
    rw [scatter, hm, dot_incr _ _ _ _ _ _ h.1.2 hl, dot_incr _ _ _ _ _ _ h.1.1 hl,
      out, gateCost, mul_add, add_zero, add_assoc]
  | add a b num =>
    simp only [Op.bounded, Bool.and_eq_true, decide_eq_true_eq] at h
    simp only [scatter, out, gateCost, product, cin]
    split
    · rw [dot_incr _ _ _ _ _ _ h.1.2 (show j-1<32 by omega), dot_incr _ _ _ _ _ _ h.1.2 hj,
        dot_incr _ _ _ _ _ _ h.1.1.2 hj, dot_incr _ _ _ _ _ _ h.1.1.1 hj]
      simp only [add_mul, mul_add]
      ac_rfl
    · rw [dot_incr _ _ _ _ _ _ h.1.2 hj, dot_incr _ _ _ _ _ _ h.1.1.2 hj,
        dot_incr _ _ _ _ _ _ h.1.1.1 hj]
      simp only [add_zero, zero_add, add_mul, mul_add]
      ac_rfl

def step (n : Nat) (op : Op) (weights : Weights) (adj : Store) : Store :=
  visit 32 (fun j => scatter weights op (adj n j) j) adj

theorem dot_step (v adj : Store) (weights : Weights) (op : Op)
    (n : Nat) (h : op.bounded n) (hv : ∀ j, j < 32 → v n j = out v j op) :
    dot n (step n op weights adj) v =
      dot (n+1) adj v + ∑ j ∈ range 32, gateCost v weights j op := by
  rw [step, dot_visit _ _ _ _ _ (fun j => adj n j * v n j + gateCost v weights j op)]
  · simp only [dot, sum_add_distrib, sum_range_succ _ n, add_assoc]
  · intro j hj b
    rw [dot_scatter v b weights op _ n j hj h, hv j hj]

end
end FlatTranspose
