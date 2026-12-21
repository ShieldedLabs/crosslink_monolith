module

public import RingMap

@[expose] public section

/-! After the two random rows of the ring switch, one further scalar
    batches the switching target, the block claims and the out-of-domain
    value. The side claims are fixed before these last challenges. -/
namespace FatPointer.HashRounds.RingBatch
open Packing RingMap Protocol
variable {K : Type} [Field K] {n : ℕ}

def combine (z : K) (a : Fin n → K) :=
  (List.ofFn a).reverse.foldl (fun v x => z * (v + x)) 0

theorem combine_eq (z u : K) (a : Fin n → K) :
    u + combine z a = Binding.weighted (Fin.cons u a) z := by
  induction n generalizing u with
  | zero => simp [combine, Binding.weighted]
  | succ n ih =>
    have step : combine z a = z * (a 0 + combine z (Fin.tail a)) := by
      simp [combine, List.ofFn_succ, Fin.tail_def, add_comm]
    rw [step, ih, Fin.cons_self_tail, Binding.weighted, Binding.weighted,
      Fin.sum_univ_succ (n := n+1)]
    simp only [Fin.cons_zero, Fin.cons_succ, Fin.val_zero, pow_zero, one_mul, Fin.val_succ,
      pow_succ', Finset.mul_sum, mul_assoc]

theorem powers (z : K) (a : Fin n → K) :
    combine z a = ∑ i, z^(i.val+1) * a i := by
  have h := combine_eq z 0 a
  rw [Binding.weighted, Fin.sum_univ_succ] at h
  simpa using h

theorem distribute {I : Type} [Fintype I] (z : K) (w v : I → K) (a : Fin n → I → K) :
    (∑ i, w i * v i) + combine z (fun j => ∑ i, a j i * v i) =
      ∑ i, (w i + combine z (fun j => a j i)) * v i := by
  simp only [powers, add_mul, Finset.sum_add_distrib, Finset.mul_sum, Finset.sum_mul, mul_assoc]
  rw [Finset.sum_comm (s := (Finset.univ : Finset (Fin n)))]

open Wiring

theorem basis [CharP K 2] {d : ℕ} (f g : Random K) (z : K)
    (r t : Fin d → K) (p : Fin n → Fin d → K) :
    weight f g r t + combine z (fun j => ∏ l, (1 + p j l + t l)) =
      mass (List.ofFn t) (d := d) (fun i =>
        phi f g (eqWeight (List.ofFn r) i.val) +
        combine z (fun j => eqWeight (List.ofFn (p j)) i.val)) := by
  have eq (j : Fin n) :
      (∏ l, (1 + p j l + t l)) =
      mass (List.ofFn t) (d := d) (fun i => eqWeight (List.ofFn (p j)) i.val) := by
    simpa [frob] using (eq_frob 0 (p j) t).symm
  simp only [RingMap.weight_eq, eq, mass]
  simpa only [mul_comm] using distribute z (fun i : Fin (2^d) =>
    phi f g (eqWeight (List.ofFn r) i.val)) (fun i => eqWeight (List.ofFn t) i.val)
    (fun j i => eqWeight (List.ofFn (p j)) i.val)

variable [CharP K 2] [Fintype K] [DecidableEq K]

def wins (x : K) (s t : Slices K) (a b : Fin n → K) :=
  ∑ p : Random K × Random K,
    (Finset.univ.filter fun z =>
      target x s p.2 p.1 + combine z a = target x t p.2 p.1 + combine z b).card

omit [CharP K 2] in
theorem batch_roots (u v : K) (a b : Fin n → K) (ne : u ≠ v ∨ a ≠ b) :
    (Finset.univ.filter fun z => u + combine z a = v + combine z b).card ≤ n := by
  have diff : (Fin.cons u a : Fin (n+1) → K) ≠ Fin.cons v b := by
    intro eq
    have h : u = v := by simpa using congrFun eq 0
    have k : a = b := by
      funext i
      simpa using congrFun eq (Fin.succ i)
    exact ne.elim (· h) (· k)
  simp only [combine_eq]
  exact Binding.roots _ _ diff

theorem map_roots (x : K) (distinct : Function.Injective (orbit x))
    (s t : Slices K) (a b : Fin n → K) (wrong : s ≠ t ∨ a ≠ b) :
    (Finset.univ.filter fun p : Random K × Random K =>
      target x s p.2 p.1 = target x t p.2 p.1 ∧ a = b).card * Fintype.card K ≤
        2 * Fintype.card (Random K × Random K) := by
  by_cases e : a = b
  · simp only [e, and_true]
    rw [Fintype.card_prod, Finset.card_filter, Fintype.sum_prod_type]
    simpa only [Finset.card_filter] using collision x distinct s t (wrong.resolve_right (not_not.mpr e))
  · simp [e]

/-- This applies even when every side claim is wrong, and also when
    only a side claim is wrong. The last power of z is n. -/
theorem joint (x : K) (distinct : Function.Injective (orbit x))
    (s t : Slices K) (a b : Fin n → K) :
    Bound (Fintype.card K) (Fintype.card K ^ 17) (2+n) (wins x s t a b)
      (s ≠ t ∨ a ≠ b) := by
  have size : Fintype.card K ^ 17 =
      Fintype.card (Random K × Random K) * Fintype.card K := by
    rw [Fintype.card_prod, Fintype.card_fun, Fintype.card_fin, ← pow_add, ← pow_succ]
  rw [size]
  unfold wins
  apply Protocol.split (fun p : Random K × Random K =>
    target x s p.2 p.1 = target x t p.2 p.1 ∧ a = b)
  · exact map_roots x distinct s t a b
  · intro p
    constructor
    · exact (Finset.card_filter_le _ _).trans_eq Finset.card_univ
    · intro ne
      apply Nat.mul_le_mul_right
      apply batch_roots
      by_cases e : a = b
      · exact Or.inl (fun h => ne ⟨h, e⟩)
      · exact Or.inr e

end FatPointer.HashRounds.RingBatch
