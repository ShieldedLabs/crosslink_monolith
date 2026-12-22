module

public import HashBinding

@[expose] public section

/-! Composable path counts for the two kinds of quadratic message in
    the interactive BLAKE3 reduction. A reply tree can choose any next
    message as a function of the entire prefix of challenges. -/
namespace FatPointer.HashRounds.Protocol

variable {K : Type} [Field K] [Fintype K] [DecidableEq K] {n d : ℕ}

structure Bound (q total err count : ℕ) (wrong : Prop) : Prop where
  all : count ≤ total
  sound : wrong → count * q ≤ err * total

theorem reject {q total err : ℕ} {wrong : Prop} : Bound q total err 0 wrong :=
  ⟨Nat.zero_le _, fun _ => by simp⟩

theorem split {I : Type} [Fintype I] (same : I → Prop) [DecidablePred same]
    (q total err extra : ℕ) (count : I → ℕ) (wrong : Prop)
    (localBound : wrong → (Finset.univ.filter same).card * q ≤ extra * Fintype.card I)
    (next : ∀ i, Bound q total err (count i) (¬ same i)) :
    Bound q (Fintype.card I * total) (extra + err) (∑ i, count i) wrong := by
  constructor
  · apply (Finset.sum_le_sum fun i _ => (next i).all).trans
    simp
  · intro h
    exact Binding.combine same q total extra err count (localBound h)
      (fun i => (next i).all) (fun i => (next i).sound)

omit [Field K] [DecidableEq K] in
theorem uniform (total err : ℕ) (same : K → Prop) [DecidablePred same]
    (count : K → ℕ) (wrong : Prop) (extra : ℕ)
    (localBound : wrong → (Finset.univ.filter same).card ≤ extra)
    (next : ∀ i, Bound (Fintype.card K) total err (count i) (¬ same i)) :
    Bound (Fintype.card K) (Fintype.card K * total) (extra + err) (∑ i, count i) wrong :=
  split same _ _ _ _ count wrong (fun h => Nat.mul_le_mul_right _ (localBound h)) next

inductive Plan (K M : Type) : ℕ → Type
  | done : Plan K M 0
  | send {k : ℕ} (msg : M) (responses : K → Plan K M k) : Plan K M (k+1)

abbrev Close (K : Type) (d : ℕ) := (Fin d → K) → K → ℕ

def tail (z : Close K (d+1)) (x : K) : Close K d := fun t => z (Fin.cons x t)

/-- `read_layer` transmits two coefficients per round. -/
def gkr : {k : ℕ} → Plan K (K × K) k → K → Close K k → ℕ
  | 0, .done, c, z => z Fin.elim0 c
  | _+1, .send m next, c, z =>
    ∑ x, gkr (next x) (LinkSumcheck.step c m x) (tail z x)

/-- A terminal comparison with error `e / q` gives a bound
    `(2*d + e) / q` for an incorrect initial layer claim. -/
theorem gkr_bound (two : (1 : K) + 1 = 0) (a : Layer.Grid K n d) (p : Plan K (K × K) d)
    (c : K) (z : Close K d) (total e : ℕ)
    (last : ∀ t v, Bound (Fintype.card K) total e (z t v)
      (v ≠ ∑ j, Layer.term (Layer.last a t j))) :
    Bound (Fintype.card K) (Fintype.card K ^ d * total) (2*d + e)
      (gkr p c z) (c ≠ Layer.sum a) := by
  induction p generalizing c with
  | done =>
    simpa [gkr, Layer.sum, Layer.last] using last Fin.elim0 c
  | @send k m next ih =>
    rw [gkr, pow_succ', mul_assoc, show 2*(k+1)+e = 2+(2*k+e) by omega]
    apply uniform _ _ (fun x => LinkSumcheck.step c m x =
      LinkSumcheck.step (Layer.sum a) (Layer.coeff a) x)
    · exact fun bad => LinkSumcheck.false_round two bad m (Layer.coeff a)
    · intro x
      rw [Layer.round two]
      apply ih
      intro t v
      simpa [tail, Layer.last] using last (Fin.cons x t) v

section Factored
open Polynomial

noncomputable def quadratic (m : Message K) :=
  LinkSumcheck.poly (m.c₁ + m.c₂) (m.c₀, m.c₂)

omit [Fintype K] [DecidableEq K] in
theorem quadratic_eval (two : (1 : K) + 1 = 0) (m : Message K) (x : K) :
    Polynomial.eval x (quadratic m) = HashRounds.eval m x := by
  simp only [quadratic, LinkSumcheck.poly_eval, LinkSumcheck.step, HashRounds.eval]
  rw [add_assoc m.c₁, LinkSumcheck.cancel two, add_zero]

omit [Fintype K] [DecidableEq K] in
theorem endpoints (two : (1 : K) + 1 = 0) (m : Message K) (x : K) :
    check m x = HashRounds.eval m 0 + x * (HashRounds.eval m 0 + HashRounds.eval m 1) := by
  simp only [check, HashRounds.eval, zero_mul, add_zero, one_mul]
  rw [← add_assoc m.c₀, LinkSumcheck.cancel two, zero_add]

theorem false_round (two : (1 : K) + 1 = 0) (a b : Message K) (s : K)
    (wrong : check a s ≠ check b s) :
    (Finset.univ.filter fun x => HashRounds.eval a x = HashRounds.eval b x).card ≤ 2 := by
  have nz : quadratic a - quadratic b ≠ 0 := by
    intro h
    have ev (x : K) : HashRounds.eval a x = HashRounds.eval b x := by
      rw [← quadratic_eval two, ← quadratic_eval two, sub_eq_zero.mp h]
    exact wrong (by rw [endpoints two a, endpoints two b, ev, ev])
  have deg (m : Message K) : (quadratic m).natDegree ≤ 2 := LinkSumcheck.quadratic _ _
  apply le_trans _ ((Multiset.toFinset_card_le _).trans ((card_roots' _).trans
    ((natDegree_sub_le (quadratic a) (quadratic b)).trans (max_le (deg _) (deg _)))))
  apply Finset.card_le_card
  intro x hx
  rw [Multiset.mem_toFinset, mem_roots nz, IsRoot.def, eval_sub, quadratic_eval two,
    quadratic_eval two]
  exact sub_eq_zero.mpr (Finset.mem_filter.mp hx).2

end Factored

/-- The verifier checks the supplied three coefficients before continuing
    at a fresh challenge. Rejection contributes zero accepting paths. -/
def calls : {k : ℕ} → Plan K (Message K) k → (Fin k → K) → K → Close K k → ℕ
  | 0, .done, _, c, z => z Fin.elim0 c
  | _+1, .send m next, s, c, z =>
    if c = check m (s 0) then
      ∑ x, calls (next x) (Fin.tail s) (eval m x) (tail z x)
    else 0

def stepTable (a : Table K (d+1)) (x : K) : Table K d :=
  fun i => foldRow (pair a 0 i) (pair a 1 i) x

open Binding

def honest (a : Table K (d+1)) (ρ : K) (s : Fin (d+1) → K) :=
  message (List.ofFn (Fin.tail s)) (pair (vector a ρ) 0) (pair (vector a ρ) 1)
    (fun i => curvature (FieldWires.powers ρ) (pair a 0 i) (pair a 1 i))

omit [Fintype K] [DecidableEq K] in
theorem honest_check (two : (1 : K) + 1 = 0) (a : Table K (d+1)) (ρ : K)
    (s : Fin (d+1) → K) : check (honest a ρ s) (s 0) = actual a ρ s := by
  rw [honest, message_check two, actual, List.ofFn_succ]
  rfl

omit [Fintype K] [DecidableEq K] in
theorem honest_eval (two : (1 : K) + 1 = 0) (a : Table K (d+1)) (ρ : K)
    (s : Fin (d+1) → K) (out : ∀ i, outputs (a i)) (x : K) :
    eval (honest a ρ s) x = actual (stepTable a x) ρ (Fin.tail s) := by
  rw [honest, message_eval, actual]
  apply congrArg (mass (List.ofFn (Fin.tail s)))
  funext i
  exact (residual_fold two (FieldWires.powers ρ) (pair a 0 i) (pair a 1 i) x
    (out _) (out _)).symm

theorem calls_bound (two : (1 : K) + 1 = 0) (ρ : K) (a : Table K d)
    (out : ∀ i, outputs (a i)) (p : Plan K (Message K) d) (s : Fin d → K)
    (c : K) (z : Close K d) (total e : ℕ)
    (last : ∀ t v, Bound (Fintype.card K) total e (z t v)
      (v ≠ residual (FieldWires.powers ρ) (folded a t))) :
    Bound (Fintype.card K) (Fintype.card K ^ d * total) (2*d + e)
      (calls p s c z) (c ≠ actual a ρ s) := by
  induction p generalizing c with
  | done =>
    simpa [calls, actual, vector, mass, Wiring.eqWeight, folded] using last Fin.elim0 c
  | @send k m next ih =>
    rw [calls, pow_succ', mul_assoc, show 2*(k+1)+e = 2+(2*k+e) by omega]
    split
    · rename_i h
      apply uniform _ _ (fun x => eval m x = eval (honest a ρ s) x)
      · intro wrong
        apply false_round two m (honest a ρ s) (s 0)
        rwa [honest_check two, ← h]
      · intro x
        rw [honest_eval two _ _ _ out]
        apply ih
        · intro i
          exact fold_outputs _ _ _ (out _) (out _)
        · intro t v
          unfold stepTable
          simpa [tail, folded] using last (Fin.cons x t) v
    · exact reject

end FatPointer.HashRounds.Protocol
