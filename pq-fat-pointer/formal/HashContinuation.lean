module

public import HashSoundness

@[expose] public section

/-! Compare an ideal last check with an additional interactive
    reduction. The prover can choose its continuation after seeing
    the whole prefix. No independence of its messages is required. -/
namespace FatPointer.HashRounds.Continuation
open Protocol Soundness FieldWires

/-- Among `total` prefixes, `before` pass the ideal check. Each prefix
    has `size` possible suffixes. The extended protocol accepts `after`
    paths in total, at an additional cost of at most `err / q`. -/
def Extends (q total size err before after : ℕ) : Prop :=
  after * q ≤ (before * q + err * total) * size

variable {q total size err : ℕ}

theorem aggregate {I : Type} [Fintype I] {a b : I → ℕ}
    (step : ∀ i, Extends q total size err (a i) (b i)) :
    Extends q (Fintype.card I * total) size err (∑ i, a i) (∑ i, b i) := by
  unfold Extends at *
  rw [Finset.sum_mul (f := b)]
  apply (Finset.sum_le_sum fun i _ => step i).trans
  rw [← Finset.sum_mul, Finset.sum_add_distrib, ← Finset.sum_mul, Finset.sum_const,
    smul_eq_mul, Finset.card_univ]
  exact le_of_eq (by ring)

theorem extend_bound {cost a b : ℕ} (step : Extends q total size err a b)
    (prev : a * q ≤ cost * total) : b * q ≤ (cost+err) * (total*size) := by
  apply le_trans step
  rw [← mul_assoc, add_mul cost err]
  exact Nat.mul_le_mul_right _ (Nat.add_le_add_right prev _)

theorem compose {n e a b c : ℕ} (first : Extends q total size err a b)
    (second : Extends q (total*size) n e b c) :
    Extends q total (size*n) (err+e) a c := by
  apply le_trans second
  apply (Nat.mul_le_mul_right _ (Nat.add_le_add_right first _)).trans
  exact le_of_eq (by ring)

variable {K : Type} [Field K] [Fintype K] [DecidableEq K] {d : ℕ}

omit [DecidableEq K] in
theorem layer (p : Plan K (K × K) d) (v : K) (a b : Close K d)
    (step : ∀ t c, Extends q total size err (a t c) (b t c)) :
    Extends q (Fintype.card K ^ d * total) size err (gkr p v a) (gkr p v b) := by
  induction p generalizing v with
  | done => simpa [gkr] using step Fin.elim0 v
  | @send k m next ih =>
    rw [gkr, gkr, pow_succ', mul_assoc]
    apply aggregate
    intro x
    exact ih x _ _ _ (fun t c => step (Fin.cons x t) c)

theorem call_rounds (p : Plan K (Message K) d) (s : Fin d → K) (v : K) (a b : Close K d)
    (step : ∀ t c, Extends q total size err (a t c) (b t c)) :
    Extends q (Fintype.card K ^ d * total) size err (calls p s v a) (calls p s v b) := by
  induction p generalizing v with
  | done => simpa [calls] using step Fin.elim0 v
  | @send k m next ih =>
    rw [calls, calls, pow_succ', mul_assoc]
    split
    · apply aggregate
      intro x
      exact ih x _ _ _ _ (fun t c => step (Fin.cons x t) c)
    · simp [Extends]

/-- A final check may depend on every sampled coordinate, including
    the eight word challenges and the coefficients of the last claim. -/
abbrev Ending (K : Type) (d : ℕ) :=
  K → (Fin d → K) → (Fin d → K) → (Fin 14 → K) → (Fin 4 → K) → K →
    (BitIndex → K) → Close K 8

def run (n : ℕ) (gen : K) (p : Strategy K d) (z : Ending K d) :=
  ∑ u : K × (Fin d → K),
    let r := p u.1 u.2
    calls r.messages u.2 0 fun t c =>
      let l := r.layers t
      gkr l.gates c fun g v =>
        let a := l.reply g
        if v = Layer.term a.sent then
          ∑ m : Fin 4 → K, ∑ b : K,
            let f := Layer.gateForm (matrix K) (powers u.1) g b
            let coeff := Layer.wiring f b (Layer.limb m gen 0) (Layer.limb m gen 1)
            let w := activeWeight (List.ofFn t) n
            let (lo, hi) := a.limbs m
            gkr (a.words m b) (Layer.claim w f.iv b a.sent lo hi) (z u.1 u.2 t g m b coeff)
        else 0

def exactCheck (a : Fin (2^d) → Bits) : Ending K d :=
  fun _ _ t _ _ _ c => authenticate c (foldBits (d := d) (fun i => inject (a i)) t)

theorem exact_run (a : Fin (2^d) → Bits) (n : ℕ) (gen : K) (p : Strategy K d) :
    run n gen p (exactCheck a) = count a n gen p := rfl

theorem extend (n : ℕ) (gen : K) (p : Strategy K d) (z y : Ending K d)
    (step : ∀ ρ s t g m b c r v, Extends q 1 size err (z ρ s t g m b c r v)
      (y ρ s t g m b c r v)) :
    Extends q (Fintype.card K ^ (2*d+28)) size err (run n gen p z) (run n gen p y) := by
  have total : Fintype.card K ^ (2*d+28) = Fintype.card (K × (Fin d → K)) *
      (Fintype.card K ^ d * (Fintype.card K ^ 14 * (Fintype.card (Fin 4 → K) *
        (Fintype.card K * (Fintype.card K ^ 8 * 1))))) := by
    rw [show 2*d+28 = 1+d+(d+(14+(4+(1+8)))) by omega]
    simp only [Fintype.card_prod, Fintype.card_fun, Fintype.card_fin, pow_add, pow_one, mul_one]
  rw [total]
  unfold run
  apply aggregate
  intro u
  apply call_rounds
  intro t v
  apply layer
  intro g value
  dsimp only
  split
  · apply aggregate
    intro m
    apply aggregate
    intro b
    apply layer
    exact step u.1 u.2 t g m b _
  · simp [Extends]

open Blake3
theorem interactive (two : (1 : K) + 1 = 0) (a : Fin (2^d) → Bits) (n : ℕ) (cap : n ≤ 2^d)
    (bad : ∃ i, i.val < n ∧ ¬ valid (block (a i)) (carryTape (a i)) (output (a i)))
    (gen : K) (p : Strategy K d) (z : Ending K d)
    (step : ∀ ρ s t g m b c r v, Extends (Fintype.card K) 1 size err
      (exactCheck a ρ s t g m b c r v) (z ρ s t g m b c r v)) :
    run n gen p z * Fintype.card K ≤ (11055+3*d+err) * (Fintype.card K ^ (2*d+28) * size) :=
  extend_bound (extend n gen p _ z step) (Soundness.interactive two a n cap bad gen p)

end FatPointer.HashRounds.Continuation
