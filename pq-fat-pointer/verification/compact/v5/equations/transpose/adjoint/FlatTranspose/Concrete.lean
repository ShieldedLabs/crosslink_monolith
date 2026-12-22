module
public import FlatTranspose.Trace
@[expose] public section

namespace FlatTranspose
open ScalarBridge Finset
noncomputable section

/-- Check add numbers in order, including the last carry lane. -/
def ordered : Nat → List Op → Bool
  | i, [] => i == 336
  | i, .mix .. :: rest => ordered i rest
  | i, .add _ _ k :: rest => i == k && ordered (i+1) rest

set_option maxRecDepth 12000 in
set_option maxHeartbeats 3000000 in
theorem shape : tape.length = 560 ∧ valid 376 tape ∧ ordered 0 tape := by decide +kernel

theorem state_bounded (i : Nat) (hi : i < 16) : state i < 376+tape.length := by
  rw [shape.1]
  have h : ∀ j : Fin 16, state j.val < 376+560 := by decide +kernel
  exact h ⟨i,hi⟩

theorem native_transpose (w : Weights) (row : Nat → E) (active : E) :
    let adj := transpose tape state w
    evaluate (flatten adj) row + active * constant adj =
      forward tape state w row active :=
  transpose_identity tape state w row active shape.2.1 state_bounded

end
end FlatTranspose
