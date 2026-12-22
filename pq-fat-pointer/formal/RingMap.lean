module

public import HashPacking
public import Mathlib.Algebra.CharP.Reduced
public import Mathlib.Algebra.CharP.Two

@[expose] public section

/-! The two rows of eight challenges in leanVM's ring switch. Work
    over a field of characteristic two, with an embedded word generator
    whose first 64 Frobenius conjugates are distinct. -/
namespace FatPointer.HashRounds.RingMap
open Packing

variable {K : Type} [Field K] [CharP K 2]

abbrev Random (K : Type) := Fin 8 → K

def frob (n : ℕ) : K →+* K := iterateFrobenius K 2 n

theorem chain (i j : ℕ) (v : K) : frob i (frob j v) = frob (i+j) v :=
  (iterateFrobenius_add_apply K 2 i j v).symm

theorem injective (i : ℕ) : Function.Injective (frob (K := K) i) :=
  iterateFrobenius_inj K 2 i

def orbit (x : K) (i : Fin 64) := frob i.val x

def inner (g : Random K) (v : K) := ∑ b, g b * frob b.val v

def phi (f g : Random K) (v : K) := ∑ p, f p * frob (8*p.val) (inner g v)

def point (x : K) (p : Fin 8) := frob (64-8*p.val) x

def row (x : K) (s : Slices K) (p : Fin 8) (b : Fin 8) :=
  Binding.weighted (fun i => frob b.val (s i)) (point x p)

def outer (x : K) (s : Slices K) (g : Random K) (p : Fin 8) :=
  frob (8*p.val) (dot g (row x s p))

def target (x : K) (s : Slices K) (f g : Random K) := dot f (outer x s g)

theorem inner_eval (x : K) (s : Slices K) (g : Random K) (p : Fin 8) :
    dot g (row x s p) = Binding.weighted (fun i => inner g (s i)) (point x p) := by
  simp only [dot, row, Binding.weighted, inner, Finset.mul_sum]
  rw [Finset.sum_comm]
  apply Finset.sum_congr rfl
  intro i _
  apply Finset.sum_congr rfl
  intro b _
  ring

/-- The optimized evaluation uses eight polynomial evaluations and
    powers of Frobenius. It gives the same target as applying Phi to
    each slice individually and then packing. -/
theorem target_eq (x : K) (fixed : frob 64 x = x) (s : Slices K) (f g : Random K) :
    target x s f g = Binding.weighted (fun i => phi f g (s i)) x := by
  have base (p : Fin 8) : frob (8*p.val) (point x p) = x := by
    rw [point, chain, show 8*p.val+(64-8*p.val) = 64 by omega, fixed]
  unfold target dot
  simp only [outer, inner_eval, Binding.weighted, phi, map_sum, map_mul, map_pow, base,
    Finset.mul_sum]
  rw [Finset.sum_comm]
  apply Finset.sum_congr rfl
  intro i _
  apply Finset.sum_congr rfl
  intro p _
  ring

theorem shifted (x : K) (s : Slices K) (i : Fin 64) :
    let p : Fin 8 := ⟨(63-i.val) / 8, by omega⟩
    let b : Fin 8 := ⟨(63-i.val) % 8, by omega⟩
    frob (7-b.val) (row x s p b) =
      Binding.weighted (fun j => frob 7 (s j)) (frob 8 (orbit x i)) := by
  intro p b
  have hb : 7-b.val+b.val = 7 := by omega
  have hp : 7-b.val+(64-8*p.val) = 8+i.val := by
    dsimp [p, b]
    omega
  simp only [row, Binding.weighted, map_sum, map_mul, map_pow, point, orbit, chain, hb, hp]

theorem phi_sum {I : Type} [Fintype I] (f g : Random K) (v : I → K) :
    phi f g (∑ i, v i) = ∑ i, phi f g (v i) := by
  have inside : inner g (∑ i, v i) = ∑ i, inner g (v i) := by
    simp only [inner, map_sum, Finset.mul_sum]
    exact Finset.sum_comm
  simp only [phi, inside, map_sum, Finset.mul_sum]
  exact Finset.sum_comm

theorem phi_zero (f g : Random K) : phi f g 0 = 0 := by simp [phi, inner]

def pack (x : K) (bits : Fin 64 → Bool) := ∑ j, if bits j then x^j.val else 0

/-- The equations apply to arbitrary finite sets of word addresses.
    In the packed stack the address is a triple of high block, call
    and word. The evaluation weight is the Boolean equality basis. -/
theorem packed_target {I : Type} [Fintype I] (x : K) (fixed : frob 64 x = x)
    (a : I → Fin 64 → Bool) (w : I → K) (f g : Random K) :
    target x (fun j => ∑ i, if a i j then w i else 0) f g =
      ∑ i, phi f g (w i) * pack x (a i) := by
  rw [target_eq x fixed]
  simp only [Binding.weighted, phi_sum, pack, Finset.mul_sum]
  rw [Finset.sum_comm]
  apply Finset.sum_congr rfl
  intro i _
  apply Finset.sum_congr rfl
  intro j _
  split <;> simp [phi_zero, mul_comm]

theorem expanded (f g : Random K) (v : K) :
    phi f g v =
      ∑ p, ∑ b, (f p * frob (8*p.val) (g b)) * frob (8*p.val+b.val) v := by
  simp only [phi, inner, map_sum, map_mul, chain, Finset.mul_sum, mul_assoc]

variable {d : ℕ}
open Wiring

theorem eq_frob (j : ℕ) (r t : Fin d → K) :
    mass (List.ofFn t) (d := d) (fun i => frob j (eqWeight (List.ofFn r) i.val)) =
      ∏ l, (1 + frob j (r l) + t l) := by
  induction d with
  | zero => simp [mass, eqWeight]
  | succ d ih =>
    rw [List.ofFn_succ, mass_pairs, List.ofFn_succ, Fin.prod_univ_succ, ← ih, mass,
      Finset.mul_sum]
    apply Finset.sum_congr rfl
    intro i _
    have even : (2 * i.val) % 2 = 0 := by omega
    have odd : (2 * i.val + 1) % 2 = 1 := by omega
    rw [pair, pair, pair_index i 0, pair_index i 1]
    simp only [Fin.val_zero, Fin.val_one, add_zero, eqWeight, even, odd,
      ite_true, one_ne_zero, ite_false, show 2*i.val/2 = i.val by omega,
      show (2*i.val+1)/2 = i.val by omega, map_add, map_one, map_mul]
    have cancel (x y u v : K) :
        u * ((1+x) * ((1+y)*v) + x * (y*v)) = (1+y+x) * (u*v) := by
      rw [show 1+y+x = 1+y+x+(x*y+x*y) by rw [CharTwo.add_self_eq_zero, add_zero]]
      ring
    exact cancel _ _ _ _

def weight (f g : Random K) (r t : Fin d → K) :=
  ∑ p, ∑ b, (f p * frob (8*p.val) (g b)) * ∏ l, (1 + frob (8*p.val+b.val) (r l) + t l)

/-- The optimized verifier closure is the multilinear extension of the
    weights on packed words in `packed_target`. -/
theorem weight_eq (f g : Random K) (r t : Fin d → K) :
    weight f g r t = mass (List.ofFn t) (d := d)
      (fun i => phi f g (eqWeight (List.ofFn r) i.val)) := by
  simp only [weight, ← eq_frob, mass, expanded, Finset.mul_sum]
  conv_rhs => rw [Finset.sum_comm]
  apply Finset.sum_congr rfl
  intro p _
  conv_rhs => rw [Finset.sum_comm]
  apply Finset.sum_congr rfl
  intro b _
  apply Finset.sum_congr rfl
  intro i _
  ring

variable [Fintype K] [DecidableEq K]

/-- Distinct 64-vectors differ in at least one of the eight inner
    linear forms. Equality everywhere would give 64 distinct roots
    for a nonzero polynomial of degree at most 63. -/
theorem separate (x : K) (distinct : Function.Injective (orbit x))
    (s t : Slices K) (wrong : s ≠ t) : ∃ p, row x s p ≠ row x t p := by
  by_contra! eq
  let a := fun i => frob 7 (s i)
  let b := fun i => frob 7 (t i)
  have ne : a ≠ b := fun h => wrong (funext fun i => injective 7 (congrFun h i))
  let Z := {y : K // Binding.weighted a y = Binding.weighted b y}
  have hit (i : Fin 64) :
      Binding.weighted a (frob 8 (orbit x i)) = Binding.weighted b (frob 8 (orbit x i)) := by
    unfold a b
    rw [← shifted x s i, ← shifted x t i]
    simp only [eq]
  let f : Fin 64 → Z := fun i => ⟨_, hit i⟩
  have inj : Function.Injective f := by
    intro i j h
    exact distinct (injective 8 (congrArg Subtype.val h))
  have lower := Fintype.card_le_of_injective f inj
  rw [Fintype.card_fin] at lower
  have upper : Fintype.card Z ≤ 63 := by
    simpa [Z, Fintype.card_subtype] using Binding.roots a b ne
  exact (by decide : ¬ 64 ≤ 63) (lower.trans upper)

/-- The two random rows are independent. Draws can be counted in
    either order because both slice vectors are already fixed. -/
theorem collision (x : K) (distinct : Function.Injective (orbit x))
    (s t : Slices K) (wrong : s ≠ t) :
    (∑ g, (Finset.univ.filter fun f => target x s f g = target x t f g).card) *
      Fintype.card K ≤ 2 * (Fintype.card (Random K) * Fintype.card (Random K)) := by
  obtain ⟨p, hp⟩ := separate x distinct s t wrong
  apply Binding.combine (fun g => dot g (row x s p) = dot g (row x t p)) _ _ 1 1
  · rw [one_mul]
    exact linear_bound _ _ hp
  · intro g
    exact (Finset.card_filter_le _ _).trans_eq Finset.card_univ
  · intro g ne
    rw [one_mul]
    apply linear_bound (outer x s g) (outer x t g)
    intro e
    exact ne (injective (8*p.val) (congrFun e p))

end FatPointer.HashRounds.RingMap
