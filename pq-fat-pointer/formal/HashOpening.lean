module

public import HashStack
public import RingBatch

@[expose] public section

/-! Compose the BLAKE3 arithmetic and packing checks with ring
    switching. Assume the final combined opening is sound. The link
    transcript between packing and switching is left arbitrary. -/
namespace FatPointer.HashRounds.Opening
open Packing Protocol Continuation FieldWires
variable {K : Type} [Field K] [CharP K 2] [Fintype K] [DecidableEq K]
variable {b k h g n : ℕ}

/-- The two sets of side values can be arbitrary. In the verifier
    they are the claimed and true evaluations for each link block and
    the out-of-domain point. All values precede the 17 fresh scalars. -/
structure Last (K : Type) (n : ℕ) where
  sent : Slices K
  claimed : Fin n → K
  actual : Fin n → K

structure Reply (K : Type) (h n : ℕ) where
  first : Stack.Reply K h
  last : Slices K → (Fin h → K) → K → Last K n

def finish (x : K) (w : Column K h) (a : Blocks K h) (r : Slices K)
    (l : (Fin h → K) → K → Last K n) : Close K h :=
  fun t c =>
    let u := l t c
    if c = mass (List.ofFn t) w * dot r u.sent then
      RingBatch.wins x u.sent (physical a t) u.claimed u.actual
    else 0

theorem finish_bound (x : K) (distinct : Function.Injective (RingMap.orbit x))
    (w : Column K h) (a : Blocks K h) (r : Slices K)
    (l : (Fin h → K) → K → Last K n) (t : Fin h → K) (c : K) :
    Extends (Fintype.card K) 1 (Fintype.card K ^ 17) (2+n)
      (authenticate w a r t c) (finish x w a r l t c) := by
  have base := RingBatch.joint x distinct (l t c).sent (physical a t)
    (l t c).claimed (l t c).actual
  unfold Extends authenticate finish
  dsimp only
  split
  · rename_i same
    split
    · apply (Nat.mul_le_mul_right _ base.all).trans
      rw [mul_comm, one_mul]
      exact Nat.mul_le_mul_right _ (Nat.le_add_right _ _)
    · rename_i different
      rw [zero_mul, zero_add, mul_one]
      exact base.sound (Or.inl (fun e => different (by rw [same, e])))
  · simp

def check (x : K) (w : Column K h) (a : Blocks K h)
    (c : BitIndex → K) (r : Fin 8 → K) (v : K) (p : Reply K h n) :=
  if v = Layer.checkSlices c r p.first.sent then
    ∑ y, gkr (p.first.plan y) (dot y p.first.sent) (finish x w a y (p.last y))
  else 0

theorem check_bound (x : K) (distinct : Function.Injective (RingMap.orbit x))
    (w : Column K h) (a : Blocks K h) (c : BitIndex → K) (r : Fin 8 → K) (v : K)
    (p : Reply K h n) :
    Extends (Fintype.card K) (Fintype.card K ^ (64+h)) (Fintype.card K ^ 17) (2+n)
      (Stack.check w a c r v p.first) (check x w a c r v p) := by
  unfold Stack.check check
  split
  · have size : Fintype.card K ^ (64+h) =
        Fintype.card (Slices K) * (Fintype.card K ^ h * 1) := by
      rw [Fintype.card_fun, Fintype.card_fin, pow_add, mul_one]
    rw [size]
    unfold paths
    apply aggregate
    intro y
    exact layer _ _ _ _ (finish_bound x distinct w a y (p.last y))
  · simp [Extends]

def ending (x : K) (hg : g ≤ 2^k) (a : Fin (2^(b+k)) → Bits)
    (y : Stack.AnswersFor K (b+k) (Reply K h (g+1))) : Ending K (b+k) :=
  fun ρ s t u m β c r v =>
    check x (Stack.weight (b := b) (k := k) g h t r) (Stack.data hg h a t r)
      c r v (y ρ s t u m β c r v)

theorem interactive (x : K) (distinct : Function.Injective (RingMap.orbit x))
    (hg : g ≤ 2^k) (cap : 3*g ≤ 2^h)
    (a : Fin (2^(b+k)) → Bits) (n : ℕ) (fits : n ≤ g * 2^b)
    (pad : ∀ i, g * 2^b ≤ i.val → a i = fun _ => false)
    (bad : ∃ i, i.val < n ∧ ¬ Blake3.valid (block (a i)) (carryTape (a i)) (output (a i)))
    (p : Soundness.Strategy K (b+k)) (y : Stack.AnswersFor K (b+k) (Reply K h (g+1))) :
    run n x p (ending x hg a y) * Fintype.card K ≤
      (11059+3*(b+k)+2*h+g) * Fintype.card K ^ (2*(b+k)+109+h) := by
  have two := CharTwo.add_self_eq_zero (1 : K)
  have enough : n ≤ 2^(b+k) := by
    rw [pow_add, mul_comm]
    exact fits.trans (Nat.mul_le_mul_right _ hg)
  have e : 11059+3*(b+k)+2*h+g = 11055+3*(b+k)+(1+2*h+(2+(g+1))) := by omega
  rw [e, show 2*(b+k)+109+h = 2*(b+k)+28+(64+h+17) by omega,
    pow_add (Fintype.card K) _ (64+h+17), pow_add (Fintype.card K) (64+h) 17]
  apply Continuation.interactive two a n enough bad
  intro ρ s t u m β c r v
  have eq := Stack.reconstructed hg cap a pad t r
  let z := y ρ s t u m β c r v
  have one := Stack.replace two _ _ c _ r v z.first eq
  have two' := check_bound x distinct (Stack.weight (b := b) (k := k) g h t r)
    (Stack.data hg h a t r) c r v z
  exact compose one (by rw [one_mul]; exact two')

theorem full_size (x : K) (distinct : Function.Injective (RingMap.orbit x))
    (card : Fintype.card K = 2^192) (a : Fin (2^20) → Bits)
    (pad : ∀ i, 9 * 2^16 ≤ i.val → a i = fun _ => false)
    (bad : ∃ i, i.val < 1024*561 ∧ ¬ Blake3.valid (block (a i)) (carryTape (a i)) (output (a i)))
    (p : Soundness.Strategy K 20) (y : Stack.AnswersFor K 20 (Reply K 5 10)) :
    run (1024*561) x p (ending (b := 16) (k := 4) (g := 9) x (by decide) a y) * 2^192 ≤
      11138 * Fintype.card K ^ 154 := by
  rw [← card]
  exact interactive (b := 16) (k := 4) (g := 9) (h := 5) x distinct (by decide) (by decide)
    a (1024*561) (by decide) pad bad p y

end FatPointer.HashRounds.Opening
