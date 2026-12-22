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

section Normalization
variable [DecidableEq K]

/-- Factor a single multiplier out of both tables in a round. Taking
the high half directly at one avoids any division by zero. -/
def factor (t : K) : K := if t = 1 then 1 else 1 + t
def update (t a b : K) : K := if t = 1 then b else a + (t / (1 + t)) * b

theorem update_zero (t a : K) (h : t ≠ 1) : update t a 0 = a := by
  simp [update, h]

theorem update_scaled (two : (1 : K) + 1 = 0) (s t a b : K) :
    s * a + t * (s * a + s * b) = (s * factor t) * update t a b := by
  by_cases h : t = 1
  · have cancel : s * a + s * a = 0 := by
      simpa [add_mul] using congrArg (fun z => z * (s * a)) two
    simp [h, factor, update, ← add_assoc, cancel]
  · have nz : 1 + t ≠ 0 := fun eq => h (add_left_cancel (eq.trans two.symm))
    simp only [factor, update, h, ite_false]
    calc
      _ = s * (1 + t) * a + s * (t / (1 + t) * (1 + t)) * b := by
        rw [div_mul_cancel₀ t nz]
        ring
      _ = _ := by ring

omit [DecidableEq K] in
/-- Both message entries are sums of products. The same scaling law
holds for a grouped table of nine columns and a dense table of eighteen. -/
theorem scaled_products {ι : Type} [Fintype ι] (s : K) (a x : ι → K) :
    (∑ i, (s * a i) * (s * x i)) = s ^ 2 * ∑ i, a i * x i := by
  rw [Finset.mul_sum]
  exact Finset.sum_congr rfl fun _ _ => by ring

def scaled (s : K) (a : Table K d) : Table K d := fun i j => s * a i j
def normalized (a : Table K (d+1)) (t : K) : Table K d :=
  fun i j => update t (lo a i j) (hi a i j)

theorem fold_scaled (two : (1 : K) + 1 = 0) (s t : K) (a : Table K (d+1)) :
    fold (scaled s a) t = scaled (s * factor t) (normalized a t) := by
  funext i j
  exact update_scaled two s t (lo a i j) (hi a i j)

def scaleMessage (z : K) (m : K × K) : K × K := (z * m.1, z * m.2)

omit [DecidableEq K] in
theorem message_scaled (s : K) (a x : Table K (d+1)) :
    message (scaled s a) (scaled s x) = scaleMessage (s ^ 2) (message a x) := by
  simp only [message, total, dot, scaled, scaleMessage, lo, hi, Pi.add_apply, ← mul_add,
    Finset.mul_sum, Prod.mk.injEq]
  constructor <;> apply Finset.sum_congr rfl <;> intro i _ <;>
    apply Finset.sum_congr rfl <;> intro j _ <;> ring

def messages : {k : ℕ} → Table K k → Table K k → (Fin k → K) → List (K × K)
  | 0, _, _, _ => []
  | _+1, a, x, t => message a x :: messages (fold a (t 0)) (fold x (t 0)) (Fin.tail t)

def normalizedMessages : {k : ℕ} → Table K k → Table K k → (Fin k → K) → K → List (K × K)
  | 0, _, _, _, _ => []
  | _+1, a, x, t, z => scaleMessage z (message a x) ::
      normalizedMessages (normalized a (t 0)) (normalized x (t 0)) (Fin.tail t)
        (z * (factor (t 0)) ^ 2)

/-- The optimized recurrence sends the original two scalars in every
round for any challenge sequence. The initial common multiplier is one. -/
theorem normalized_messages (two : (1 : K) + 1 = 0) (a x : Table K d)
    (t : Fin d → K) (s : K) :
    normalizedMessages a x t (s ^ 2) = messages (scaled s a) (scaled s x) t := by
  induction d generalizing s with
  | zero => rfl
  | succ d ih =>
    rw [normalizedMessages, messages, message_scaled, fold_scaled two, fold_scaled two,
      ← mul_pow, ih]

end Normalization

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
