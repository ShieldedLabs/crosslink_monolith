module

public import FieldWires
public import Terminal
public import Mathlib.Algebra.Polynomial.BigOperators

@[expose] public section

/-! Interactive batching for fixed BLAKE3 bit rows. First choose a
    field element for the powers at the gates, then sample the selector
    coordinates independently. -/
namespace FatPointer.HashRounds.Binding
open Polynomial
variable {K : Type} [Field K] {n d : ℕ}

def weighted (a : Fin n → K) (x : K) := ∑ i, x^i.val * a i

noncomputable def poly (a : Fin n → K) : K[X] := ∑ i, C (a i) * X^i.val

theorem coeff_poly (a : Fin n → K) (i : Fin n) : (poly a).coeff i.val = a i := by
  simp [poly, finsetSum_coeff, Fin.val_inj]

theorem eval_poly (a : Fin n → K) (x : K) : Polynomial.eval x (poly a) = weighted a x := by
  simp only [poly, weighted, eval_finsetSum, eval_mul, eval_C, eval_pow, eval_X]
  apply Finset.sum_congr rfl
  intro i _
  exact mul_comm _ _

theorem degree (a : Fin n → K) : (poly a).natDegree ≤ n - 1 := by
  apply natDegree_sum_le_of_forall_le
  intro i _
  apply (natDegree_mul_le ..).trans
  rw [natDegree_C, natDegree_X_pow, Nat.zero_add]
  omega

theorem roots [Fintype K] [DecidableEq K] (a b : Fin n → K) (bad : a ≠ b) :
    (Finset.univ.filter fun x => weighted a x = weighted b x).card ≤ n - 1 := by
  have nz : poly a - poly b ≠ 0 := by
    intro h
    apply bad
    funext i
    rw [← coeff_poly a i, ← coeff_poly b i, sub_eq_zero.mp h]
  apply le_trans _ ((Multiset.toFinset_card_le _).trans ((card_roots' _).trans
    ((natDegree_sub_le (poly a) (poly b)).trans (max_le (degree _) (degree _)))))
  apply Finset.card_le_card
  intro t ht
  rw [Multiset.mem_toFinset, mem_roots nz, IsRoot.def, eval_sub, eval_poly, eval_poly]
  exact sub_eq_zero.mpr (Finset.mem_filter.mp ht).2

def satisfied (a : Row K) := ∀ g, Layer.term (a g) = 0

def coefficients (a : Row K) (i : Fin (344*32)) := Layer.term (a (finProdFinEquiv.symm i))

theorem weighted_eq (a : Row K) (x : K) :
    weighted (coefficients a) x = residual (FieldWires.powers x) a := by
  unfold weighted
  rw [← Equiv.sum_comp (finProdFinEquiv (m := 344) (n := 32))]
  simp only [coefficients, Equiv.symm_apply_apply, FieldWires.powers, Layer.term, residual]

theorem gate_count [Fintype K] [DecidableEq K] (a : Row K) (bad : ¬ satisfied a) :
    (Finset.univ.filter fun x => residual (FieldWires.powers x) a = 0).card ≤ 11007 := by
  have neq : coefficients a ≠ 0 := by
    intro eq
    apply bad
    intro g
    have h := congrFun eq (finProdFinEquiv g)
    simpa only [coefficients, Equiv.symm_apply_apply, Pi.zero_apply] using h
  have h := roots _ _ neq
  have z (x : K) : weighted (n := 344*32) 0 x = 0 := by simp [weighted]
  simp only [weighted_eq, z] at h
  exact h

/-- Count a protocol stage with at most `localErr / q` exceptional
    challenges. Subsequent messages may depend on every challenge so far.
    There are `budget` possible suffixes at every node. -/
theorem combine {I : Type} [Fintype I] (bad : I → Prop) [DecidablePred bad]
    (q budget localErr nextErr : ℕ) (count : I → ℕ)
    (exc : (Finset.univ.filter bad).card * q ≤ localErr * Fintype.card I)
    (all : ∀ i, count i ≤ budget)
    (next : ∀ i, ¬ bad i → count i * q ≤ nextErr * budget) :
    (∑ i, count i) * q ≤ (localErr + nextErr) * (Fintype.card I * budget) := by
  rw [Finset.sum_mul]
  calc
    _ ≤ ∑ i, (nextErr * budget + if bad i then budget * q else 0) := by
      apply Finset.sum_le_sum
      intro i _
      split
      · exact (Nat.mul_le_mul_right _ (all i)).trans (Nat.le_add_left _ _)
      · rename_i ok
        rw [Nat.add_zero]
        exact next i ok
    _ = Fintype.card I * (nextErr * budget) + (Finset.univ.filter bad).card * q * budget := by
      rw [Finset.sum_add_distrib, ← Finset.sum_filter, Finset.sum_const, Finset.sum_const]
      simp only [Finset.card_univ, smul_eq_mul]
      ring
    _ ≤ Fintype.card I * (nextErr * budget) + localErr * Fintype.card I * budget :=
      Nat.add_le_add_left (Nat.mul_le_mul_right _ exc) _
    _ = _ := by ring

def vector (a : Table K d) (ρ : K) : Column K d :=
  fun i => residual (FieldWires.powers ρ) (a i)

def actual (a : Table K d) (ρ : K) (s : Fin d → K) :=
  mass (List.ofFn s) (vector a ρ)

section Counts
variable [Fintype K] [DecidableEq K]

theorem selector_count (two : (1 : K) + 1 = 0) (a : Table K d) (ρ : K)
    (bad : vector a ρ ≠ 0) :
    (Finset.univ.filter fun s => actual a ρ s = 0).card * Fintype.card K ≤
      d * Fintype.card (Fin d → K) := by
  have h := Terminal.collision_count (LinkSumcheck.cancel two) (vector a ρ) 0 bad
  have z (s : Fin d → K) : Terminal.value 0 s = 0 := by simp [Terminal.value]
  simp only [z] at h
  rw [Fintype.card_fun, Fintype.card_fin]
  exact h

/-- Gate batching followed by row batching for a fixed table with
    at least one violated equation. -/
theorem batching (two : (1 : K) + 1 = 0) (a : Table K d) (bad : ∃ i, ¬ satisfied (a i)) :
    (∑ ρ, (Finset.univ.filter fun s => actual a ρ s = 0).card) * Fintype.card K ≤
      (11007 + d) * (Fintype.card K * Fintype.card (Fin d → K)) := by
  obtain ⟨i, hi⟩ := bad
  apply combine (fun ρ => residual (FieldWires.powers ρ) (a i) = 0)
  · exact Nat.mul_le_mul_right _ (gate_count (a i) hi)
  · intro ρ
    exact (Finset.card_filter_le _ _).trans_eq Finset.card_univ
  · intro ρ h
    apply selector_count two
    intro eq
    exact h (congrFun eq i)

end Counts

open Blake3 FieldWires

theorem bit_eq (x y z : Bool) (h : (embed x : K) * embed y + embed z = 0) : (x && y) = z := by
  cases x <;> cases y <;> cases z <;> simp_all [embed]

theorem valid_of_satisfied (two : (1 : K) + 1 = 0) (a : Bits)
    (h : satisfied (evaluate (matrix K) (inject a) 1)) :
    valid (block a) (carryTape a) (output a) := by
  rw [valid_iff, ← wires_iff]
  constructor
  · unfold carryTape
    rw [List.length_ofFn]
  · intro w hw
    rw [← raw_active] at hw
    obtain ⟨i, hi, eq⟩ := List.mem_iff_getElem.mp hw
    let j : Fin 344 := ⟨i, by simpa only [raw_length] using hi⟩
    have he : wireAt (raw a true) j.val = w := by
      change ((raw a true)[i]?).getD _ = w
      rw [List.getElem?_eq_getElem hi, eq]
      rfl
    have hs := matrix_value two a true
    change evaluate (matrix K) (inject a) 1 = _ at hs
    rw [hs] at h
    apply BitVec.eq_of_getLsbD_eq
    intro b hb
    rw [BitVec.getLsbD_and]
    have good := h (j, ⟨b, hb⟩)
    simp only [Layer.term, load, he] at good
    exact bit_eq _ _ _ good

theorem bad_table (two : (1 : K) + 1 = 0) (a : Fin (2^d) → Bits) (calls : ℕ)
    (bad : ∃ i, i.val < calls ∧ ¬ valid (block (a i)) (carryTape (a i)) (output (a i))) :
    ∃ i, ¬ satisfied (table (K := K) a calls i) := by
  obtain ⟨i, active, invalid⟩ := bad
  refine ⟨i, ?_⟩
  rw [table, ite_eq_left active]
  exact fun h => invalid (valid_of_satisfied two _ h)

/-- Output-wire x and y are zero even for a malformed compression. -/
theorem table_outputs (two : (1 : K) + 1 = 0) (a : Fin (2^d) → Bits) (calls : ℕ)
    (i : Fin (2^d)) : outputs (table (K := K) a calls i) := by
  let v := decide (i.val < calls)
  have iv : (if i.val < calls then (1 : K) else 0) = embed v := by simp [embed, v]
  rw [table, iv, matrix_value two]
  intro g hg
  have len : 3 * (rounds 7 (block (a i)).message).length = 336 := by rw [rounds_length]
  obtain ⟨hx, hy⟩ := tail_zero (schedule (rounds 7 (block (a i)).message) (state (a i) v))
    (carryTape (a i)) (output (a i)) g.1 (len.trans_le hg)
  simp only [load, raw, hx, hy]
  simp [embed]

end FatPointer.HashRounds.Binding
