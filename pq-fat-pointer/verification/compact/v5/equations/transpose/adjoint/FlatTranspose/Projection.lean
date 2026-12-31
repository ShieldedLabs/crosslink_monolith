module
public import FlatTranspose.Tape
@[expose] public section

namespace FlatTranspose
open ScalarBridge Finset
noncomputable section

def iv (i j : Nat) : Bool := (Blake3Chunk.iv.toArray[i]?.getD 0).toNat.testBit j

def inputs (row : Nat → E) (active : E) : Store := fun i j =>
  if i < 372 then row (32*i+j) else if iv (i-372) j then active else 0

def constant (adj : Store) : E :=
  ∑ i ∈ range 4, ∑ j ∈ range 32, if iv i j then adj (372+i) j else 0

def flatten (adj : Store) (i : Nat) : E := if i < 11904 then adj (i/32) (i%32) else 0

def evaluate (coeff row : Nat → E) : E := ∑ i ∈ range 16384, coeff i * row i

theorem flatten_sum (adj : Store) (row : Nat → E) (n : Nat) :
    (∑ i ∈ range (n*32), adj (i/32) (i%32) * row i) =
      ∑ i ∈ range n, ∑ j ∈ range 32, adj i j * row (32*i+j) := by
  induction n with
  | zero => simp
  | succ n ih =>
    rw [Nat.succ_mul, sum_range_add, ih, sum_range_succ _ n]
    congr 1
    apply sum_congr rfl
    intro j hj
    have hj' := mem_range.mp hj
    rw [show (n*32+j)/32=n by omega, show (n*32+j)%32=j by omega, Nat.mul_comm n]

theorem dot_inputs (adj : Store) (row : Nat → E) (active : E) :
    dot 376 adj (inputs row active) = evaluate (flatten adj) row + active * constant adj := by
  unfold dot
  rw [show 376 = 372 + 4 by rfl, sum_range_add]
  apply congrArg₂ (· + ·)
  · unfold evaluate
    rw [show 16384 = 11904 + 4480 by rfl, sum_range_add]
    have h : (∑ i ∈ range 4480, flatten adj (11904+i) * row (11904+i)) = 0 := by
      apply sum_eq_zero
      intro i _
      simp [flatten]
    rw [h, add_zero]
    have ht : (∑ i ∈ range 372, ∑ j ∈ range 32, adj i j * inputs row active i j) =
        ∑ i ∈ range 372, ∑ j ∈ range 32, adj i j * row (32*i+j) := by
      apply sum_congr rfl
      intro i hi
      simp [inputs, mem_range.mp hi]
    rw [ht, ← flatten_sum adj row 372]
    apply sum_congr rfl
    intro i hi
    rw [flatten, ite_eq_left (mem_range.mp hi)]
  · unfold constant
    rw [mul_sum]
    apply sum_congr rfl
    intro i hi
    rw [mul_sum]
    apply sum_congr rfl
    intro j hj
    simp only [inputs, show ¬372+i<372 by omega, ite_false, Nat.add_sub_cancel_left]
    split <;> simp [mul_comm]

def transpose (ops : List Op) (s : Nat → Nat) (w : Weights) :=
  reversePass w (initAdj w s) 376 ops

def forward (ops : List Op) (s : Nat → Nat) (w : Weights)
    (row : Nat → E) (active : E) : E :=
  let v := run 376 ops (inputs row active)
  gates w ops v + ∑ i ∈ range 8, ∑ j ∈ range 32, outputCost w s v i j

theorem transpose_identity (ops : List Op) (s : Nat → Nat) (w : Weights)
    (row : Nat → E) (active : E) (h : valid 376 ops)
    (hs : ∀ i, i < 16 → s i < 376+ops.length) :
    let adj := transpose ops s w
    evaluate (flatten adj) row + active * constant adj = forward ops s w row active := by
  dsimp only [transpose, forward]
  rw [← dot_inputs, dot_reverse _ _ _ _ _ h, dot_initAdj _ _ _ _ (by omega) hs, add_comm]

end
end FlatTranspose
