module
public import FlatTranspose.Step
@[expose] public section

namespace FlatTranspose
open ScalarBridge Finset
noncomputable section

def valid : Nat → List Op → Bool
  | _, [] => true
  | n, op :: rest => op.bounded n && valid (n+1) rest

def push (v : Store) (n : Nat) (op : Op) : Store :=
  fun i j => if i = n then out v j op else v i j

def run : Nat → List Op → Store → Store
  | _, [], v => v
  | n, op :: rest, v => run (n+1) rest (push v n op)

def reversePass (weights : Weights) (final : Store) : Nat → List Op → Store
  | _, [] => final
  | n, op :: rest => step n op weights (reversePass weights final (n+1) rest)

def gates (weights : Weights) : List Op → Store → E
  | [], _ => 0
  | op :: rest, v =>
    (∑ j ∈ range 32, gateCost v weights j op) + gates weights rest v

theorem run_below (n : Nat) (ops : List Op) (v : Store) (i : Nat) (hi : i < n) :
    run n ops v i = v i := by
  induction ops generalizing n v with
  | nil => rfl
  | cons op rest ih =>
    rw [run, ih _ _ (by omega)]
    funext j
    simp [push, Nat.ne_of_lt hi]

theorem read_op (n : Nat) (op : Op) (rest : List Op) (v : Store) (j : Nat)
    (h : op.bounded n) : run n (op :: rest) v n j = out (run n (op :: rest) v) j op := by
  have he (i : Nat) (hi : i < n) : run (n+1) rest (push v n op) i = v i :=
    run_below n (op::rest) v i hi
  rw [run, run_below _ _ _ n (by omega)]
  change (if n = n then out v j op else v n j) = _
  rw [ite_eq_left rfl]
  cases op with
  | mix a b rot =>
    simp only [Op.bounded, Bool.and_eq_true, decide_eq_true_eq] at h
    rw [out, out, he a h.1.1, he b h.1.2]
  | add a b num =>
    simp only [Op.bounded, Bool.and_eq_true, decide_eq_true_eq] at h
    simp only [out, cin, he a h.1.1.1, he b h.1.1.2, he (36+num) h.1.2]

theorem dot_below (n : Nat) (ops : List Op) (v a : Store) :
    dot n a (run n ops v) = dot n a v := by
  unfold dot
  apply sum_congr rfl
  intro i hi
  rw [run_below _ _ _ i (mem_range.mp hi)]

/-- For any topologically ordered tape and arbitrary source words,
the cost accumulated by the reverse pass equals the weighted cost on
the actual forward execution. The proof makes no assumption that the
input witnesses satisfy any carry or claimed-output constraints. -/
theorem dot_reverse (n : Nat) (ops : List Op) (weights : Weights)
    (v final : Store) (h : valid n ops) :
    dot n (reversePass weights final n ops) v =
    dot (n+ops.length) final (run n ops v) + gates weights ops (run n ops v) := by
  induction ops generalizing n v with
  | nil => simp [gates, run, reversePass]
  | cons op rest ih =>
    rw [valid, Bool.and_eq_true] at h
    rw [← dot_below n (op::rest), reversePass,
      dot_step _ _ _ _ _ h.1 (fun j _ => read_op n op rest v j h.1)]
    rw [run, dot_below (n+1) rest, ih _ _ h.2, gates, List.length_cons]
    rw [show n+(rest.length+1)=n+1+rest.length by omega]
    ac_rfl

def seed (weights : Weights) (s : Nat → Nat) (i j : Nat) (adj : Store) : Store :=
  let w := (weights (336*32+i*32+j)).z
  incr (incr (incr adj (s i) j w) (s (i+8)) j w) (28+i) j w

def initAdj (weights : Weights) (s : Nat → Nat) : Store :=
  visit 8 (fun i => visit 32 (seed weights s i)) (fun _ _ => 0)

def outputCost (weights : Weights) (s : Nat → Nat) (v : Store) (i j : Nat) : E :=
  (weights (336*32+i*32+j)).z * (v (s i) j + v (s (i+8)) j + v (28+i) j)

theorem dot_initAdj (weights : Weights) (s : Nat → Nat) (v : Store) (n : Nat)
    (hn : 36 ≤ n) (hs : ∀ i, i < 16 → s i < n) :
    dot n (initAdj weights s) v =
      ∑ i ∈ range 8, ∑ j ∈ range 32, outputCost weights s v i j := by
  rw [initAdj, dot_visit _ _ _ _ _ (fun i => ∑ j ∈ range 32, outputCost weights s v i j)]
  · simp [dot]
  intro i hi adj
  apply dot_visit
  intro j hj b
  rw [seed, dot_incr _ _ _ _ _ _ (by omega) hj,
    dot_incr _ _ _ _ _ _ (hs (i+8) (by omega)) hj, dot_incr _ _ _ _ _ _ (hs i (by omega)) hj]
  simp only [outputCost, mul_add, add_assoc]

end
end FlatTranspose
