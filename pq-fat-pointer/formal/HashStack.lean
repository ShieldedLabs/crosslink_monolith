module

public import HashLayout
public import HashContinuation

@[expose] public section

/-! Count accepting transcripts from the initial BLAKE3 batching
    through the third layer, with an ideal opening of the packed stack. -/
namespace FatPointer.HashRounds.Stack
open Protocol FieldWires Packing Continuation

variable {K : Type} [Field K] {d b k h g : ℕ}

structure Reply (K : Type) (h : ℕ) where
  sent : Slices K
  plan : Slices K → Plan K (K × K) h

/-- The virtual slices are sent before the random vector in `Packing.paths`.
    Everything through the word reduction can influence this message. -/
abbrev AnswersFor (K : Type) (d : ℕ) (A : Type) :=
  K → (Fin d → K) → (Fin d → K) → (Fin 14 → K) → (Fin 4 → K) → K →
    (BitIndex → K) → (Fin 8 → K) → K → A

abbrev Answers (K : Type) (d h : ℕ) := AnswersFor K d (Reply K h)

def weight (g h : ℕ) (t : Fin (b+k) → K) (r : Fin 8 → K) : Column K h :=
  Layout.coeff g h (fun i => r (Fin.natAdd 6 i)) (fun i : Fin k => t (Fin.natAdd b i))

def data (hg : g ≤ 2^k) (h : ℕ) (a : Fin (2^(b+k)) → Bits)
    (t : Fin (b+k) → K) (r : Fin 8 → K) : Blocks K h :=
  Layout.blocks hg h (b := b) (fun i => inject (a i))
    (fun i => r (Fin.castAdd 2 i)) (fun i => t (Fin.castAdd k i))

theorem reconstructed (hg : g ≤ 2^k) (cap : 3*g ≤ 2^h) (a : Fin (2^(b+k)) → Bits)
    (pad : ∀ i, g * 2^b ≤ i.val → a i = fun _ => false)
    (t : Fin (b+k) → K) (r : Fin 8 → K) :
    virtual (weight (b := b) (k := k) g h t r) (data hg h a t r) =
      Layer.slices (foldBits (d := b+k) (fun i => inject (a i)) t) r := by
  have zero (i) (hi : g * 2^b ≤ i.val) : (inject (a i) : BitIndex → K) = 0 := by
    rw [pad _ hi]
    funext j
    simp [inject, embed]
  have eq := Layout.slices hg cap _ zero (fun i => r (Fin.castAdd 2 i))
    (fun i => t (Fin.castAdd k i)) (fun i => r (Fin.natAdd 6 i)) (fun i => t (Fin.natAdd b i))
  rw [Fin.append_castAdd_natAdd, Fin.append_castAdd_natAdd] at eq
  exact eq

variable [Fintype K] [DecidableEq K]

def check (w : Column K h) (a : Blocks K h) (c : BitIndex → K) (r : Fin 8 → K) (v : K)
    (l : Reply K h) :=
  if v = Layer.checkSlices c r l.sent then paths w a l.sent l.plan else 0

theorem replace (two : (1 : K) + 1 = 0) (w : Column K h) (a : Blocks K h)
    (c x : BitIndex → K) (r : Fin 8 → K) (v : K) (l : Reply K h)
    (eq : virtual w a = Layer.slices x r) :
    Extends (Fintype.card K) 1 (Fintype.card K ^ (64+h)) (1+2*h)
      (Soundness.authenticate c x r v) (check w a c r v l) := by
  have base := sound two w a l.sent l.plan
  unfold Extends Soundness.authenticate check
  split
  · rename_i same
    split
    · apply (Nat.mul_le_mul_right _ base.all).trans
      rw [mul_comm, one_mul]
      exact Nat.mul_le_mul_right _ (Nat.le_add_right _ _)
    · rename_i different
      rw [zero_mul, zero_add, mul_one]
      exact base.sound (fun e => different (by rw [same, e, eq]))
  · simp

def ending (hg : g ≤ 2^k) (a : Fin (2^(b+k)) → Bits)
    (y : Answers K (b+k) h) : Ending K (b+k) :=
  fun ρ s t u m β c r v =>
    check (weight (b := b) (k := k) g h t r) (data hg h a t r) c r v (y ρ s t u m β c r v)

theorem interactive (two : (1 : K) + 1 = 0) (hg : g ≤ 2^k) (cap : 3*g ≤ 2^h)
    (a : Fin (2^(b+k)) → Bits) (n : ℕ) (fits : n ≤ g * 2^b)
    (pad : ∀ i, g * 2^b ≤ i.val → a i = fun _ => false)
    (bad : ∃ i, i.val < n ∧ ¬ Blake3.valid (block (a i)) (carryTape (a i)) (output (a i)))
    (gen : K) (p : Soundness.Strategy K (b+k)) (y : Answers K (b+k) h) :
    run n gen p (ending hg a y) * Fintype.card K ≤
      (11056+3*(b+k)+2*h) * Fintype.card K ^ (2*(b+k)+92+h) := by
  have enough : n ≤ 2^(b+k) := by
    rw [pow_add, mul_comm]
    exact fits.trans (Nat.mul_le_mul_right _ hg)
  rw [show 11056+3*(b+k)+2*h = 11055+3*(b+k)+(1+2*h) by omega,
    show 2*(b+k)+92+h = 2*(b+k)+28+(64+h) by omega, pow_add (Fintype.card K) _ (64+h)]
  apply Continuation.interactive two a n enough bad
  intro ρ s t u m β c r v
  exact replace two _ _ _ _ _ _ _ (reconstructed hg cap a pad t r)

/-- 1,024 signatures, each with 561 compression calls. Nine groups of
    65,536 rows per strip give 27 stored positions in a 32-block cube. -/
theorem full_size (two : (1 : K) + 1 = 0) (card : Fintype.card K = 2^192)
    (a : Fin (2^20) → Bits)
    (pad : ∀ i, 9 * 2^16 ≤ i.val → a i = fun _ => false)
    (bad : ∃ i, i.val < 1024*561 ∧ ¬ Blake3.valid (block (a i)) (carryTape (a i)) (output (a i)))
    (gen : K) (p : Soundness.Strategy K 20) (y : Answers K 20 5) :
    run (1024*561) gen p (ending (b := 16) (k := 4) (g := 9) (by decide) a y) * 2^192 ≤
      11126 * Fintype.card K ^ 137 := by
  rw [← card]
  exact interactive (b := 16) (k := 4) (g := 9) (h := 5) two (by decide) (by decide) a
    (1024*561) (by decide) pad bad gen p y

end FatPointer.HashRounds.Stack
