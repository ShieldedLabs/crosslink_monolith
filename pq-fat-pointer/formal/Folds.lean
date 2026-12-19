module

public import Terminal
public import Mathlib.Algebra.BigOperators.Fin

@[expose] public section

/-! The honest prover folds the high coordinate first. Recover its exact
claim after any number of rounds, including when some rows are zero. -/
namespace FatPointer.Folds
open LinkSumcheck Wiring

variable {K : Type} [Field K] {d : ℕ}

/-- One column family of the padded table. -/
abbrev Table (K : Type) (d : ℕ) := Fin (2^d) → Col → K

theorem splitSize (d : ℕ) : 2^d + 2^d = (2:ℕ)^(d+1) := by rw [pow_succ, Nat.mul_two]

def lo (a : Table K (d+1)) : Table K d :=
  fun i => a (Fin.cast (splitSize d) (Fin.castAdd _ i))
def hi (a : Table K (d+1)) : Table K d :=
  fun i => a (Fin.cast (splitSize d) (Fin.natAdd _ i))
def fold (a : Table K (d+1)) (t : K) : Table K d :=
  fun i j => lo a i j + t * (lo a i j + hi a i j)

def total (a x : Table K d) : K := ∑ i, dot (a i) (x i)
def message (a x : Table K (d+1)) : K × K :=
  (total (lo a) (lo x), total (lo a + hi a) (lo x + hi x))

theorem halves (a x : Table K (d+1)) :
    total a x = total (lo a) (lo x) + total (hi a) (hi x) := by
  unfold total
  rw [← Equiv.sum_comp (finCongr (splitSize d)), Fin.sum_univ_add]
  rfl

theorem next (two : (1:K)+1 = 0) (a x : Table K (d+1)) (t : K) :
    step (total a x) (message a x) t = total (fold a t) (fold x t) := by
  rw [halves]
  simp only [message,total,dot,Pi.add_apply,fold, ← Finset.sum_add_distrib]
  simp_rw [← fold_product two]
  simp only [step,mul_add,Finset.mul_sum,Finset.sum_add_distrib]

/-- Challenges arrive in time order. The table index loses the high
bit in each round, as in the two slices of links.rs. -/
def endRow : {k : ℕ} → Table K k → (Fin k → K) → Col → K
  | 0, a, _ => a 0
  | _+1, a, t => endRow (fold a (t 0)) (Fin.tail t)

def run : {k : ℕ} → Table K k → Table K k → (Fin k → K) → K → K
  | 0, _, _, _, s => s
  | _+1, a, x, t, s => run (fold a (t 0)) (fold x (t 0)) (Fin.tail t)
      (step s (message a x) (t 0))

theorem honest (two : (1:K)+1 = 0) (a x : Table K d) (t : Fin d → K) :
    run a x t (total a x) = dot (endRow a t) (endRow x t) := by
  induction d with
  | zero => simp [run,total,endRow]
  | succ d ih => rw [run, next two, ih, endRow, endRow]

theorem low_weight (r : List K) (t : K) (i : Fin (2^d)) (h : r.length = d) :
    eqWeight (r ++ [t]) i.val = (1+t) * eqWeight r i.val := by
  rw [eqWeight_append, h, Nat.div_eq_of_lt i.isLt, Nat.mod_eq_of_lt i.isLt]
  simp [eqWeight]

theorem high_weight (r : List K) (t : K) (i : Fin (2^d)) (h : r.length = d) :
    eqWeight (r ++ [t]) (2^d+i.val) = t * eqWeight r i.val := by
  have pos : 0 < 2^d := Nat.two_pow_pos _
  rw [eqWeight_append, h, Nat.add_div_left _ pos, Nat.div_eq_of_lt i.isLt,
    Nat.add_mod_left, Nat.mod_eq_of_lt i.isLt]
  simp [eqWeight]

/-- In particular the reversal in links.rs is the correct orientation
for the low-coordinate-first equality table and the high-first folds. -/
theorem endRow_eq (a : Table K d) (t : Fin d → K) (j : Col) :
    endRow a t j = ∑ i, eqWeight (List.ofFn t).reverse i.val * a i j := by
  induction d with
  | zero => simp [endRow,eqWeight]
  | succ d ih =>
    rw [endRow, ih, List.ofFn_succ, List.reverse_cons,
        ← Equiv.sum_comp (finCongr (splitSize d)), Fin.sum_univ_add, ← Finset.sum_add_distrib]
    apply Finset.sum_congr rfl
    intro i _
    let r := (List.ofFn (Fin.tail t)).reverse
    have len : r.length = d := by simp [r]
    change eqWeight r i.val * (lo a i j + t 0 * (lo a i j + hi a i j)) =
      eqWeight (r ++ [t 0]) i.val * lo a i j +
      eqWeight (r ++ [t 0]) (2^d + i.val) * hi a i j
    rw [low_weight _ _ _ len, high_weight _ _ _ len]
    ring

/-- The verifier's initial constant and reconstructed matrix opening
match the prover for every valid padded trace and all challenges. -/
theorem complete (two : ∀ a : K, a+a = 0) (xs : List (Wire K (2^d)))
    (x : Table K d) (valid : Satisfies xs x)
    (r : Fin (2^d) → K) (c : Col → K) (t : Fin d → K) :
    let w := dense r c xs
    run w.matrix x t w.constant =
      dot (project w (fun i => eqWeight (List.ofFn t).reverse i.val)) (endRow x t) := by
  let w := dense r c xs
  have init : total w.matrix x = w.constant := by
    have e := LinkSecurity.initial_claim two r c xs x
    rw [Wiring.complete two xs x valid, add_zero] at e
    refine Eq.trans ?_ e
    apply Finset.sum_congr rfl
    intro i _
    exact Finset.sum_congr rfl fun _ _ => mul_comm _ _
  have ev : endRow w.matrix t =
      project w (fun i => eqWeight (List.ofFn t).reverse i.val) :=
    funext (endRow_eq w.matrix t)
  exact (congrArg (run w.matrix x t) init.symm).trans
    ((honest (two 1) w.matrix x t).trans (congrArg (fun z => dot z (endRow x t)) ev))

end FatPointer.Folds
