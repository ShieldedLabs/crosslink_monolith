module

public import HashProtocol

@[expose] public section

/-! The third GKR layer in engine/src/flat/packing.rs. The first
    64 slices are fixed before 64 independent challenges are sampled.
    The final slices refer to the smaller, physically packed table. -/
namespace FatPointer.HashRounds.Packing
open Protocol
variable {K : Type} [Field K] {n h : ℕ}

def dot (r a : Fin n → K) := ∑ j, r j * a j

theorem recover (a b : Fin n → K) (i : Fin n) (ne : a i ≠ b i)
    (x y : Fin n → K) (hx : dot x a = dot x b) (hy : dot y a = dot y b)
    (agree : ∀ j, j ≠ i → x j = y j) : x = y := by
  funext j
  by_cases hj : j = i
  · subst j
    have eq : ∑ j, (x j - y j) * (a j - b j) = 0 := by
      unfold dot at hx hy
      simp only [sub_mul, mul_sub, Finset.sum_sub_distrib, hx, hy, sub_self]
    rw [Finset.sum_eq_single i (fun k _ diff => by rw [agree _ diff, sub_self, zero_mul])
        (by simp)] at eq
    exact sub_eq_zero.mp ((mul_eq_zero.mp eq).resolve_right (sub_ne_zero.mpr ne))
  · exact agree _ hj

/-- For every matching vector, the coordinate at i is determined by
    the others. Replacing it by any scalar gives an injection from
    matching vectors times K into all vectors. -/
theorem linear_bound [Fintype K] [DecidableEq K] (a b : Fin n → K) (wrong : a ≠ b) :
    (Finset.univ.filter fun r => dot r a = dot r b).card * Fintype.card K ≤
      Fintype.card (Fin n → K) := by
  obtain ⟨i, hi⟩ := Function.ne_iff.mp wrong
  let S := {r : Fin n → K // dot r a = dot r b}
  let f : S × K → (Fin n → K) := fun z => Function.update z.1.val i z.2
  have inj : Function.Injective f := by
    rintro ⟨x, s⟩ ⟨y, t⟩ eq
    apply Prod.ext
    · apply Subtype.ext
      apply recover a b i hi _ _ x.property y.property
      intro j hj
      simpa [f, hj] using congrFun eq j
    · simpa [f] using congrFun eq i
  simpa [S, Fintype.card_prod, Fintype.card_subtype] using Fintype.card_le_of_injective f inj

abbrev Slices (K : Type) := Fin 64 → K
abbrev Blocks (K : Type) (h : ℕ) := Fin (2^h) → Slices K

def grid (w : Column K h) (a : Blocks K h) (r : Slices K) : Layer.Grid K 64 h :=
  fun i j => ⟨r j * w i, a i j, 0⟩

def virtual (w : Column K h) (a : Blocks K h) : Slices K :=
  fun j => ∑ i, w i * a i j

def physical (a : Blocks K h) (t : Fin h → K) : Slices K :=
  fun j => mass (List.ofFn t) (d := h) (fun i => a i j)

theorem sum_grid (w : Column K h) (a : Blocks K h) (r : Slices K) :
    Layer.sum (grid w a r) = dot r (virtual w a) := by
  unfold Layer.sum
  rw [Finset.sum_comm]
  simp only [virtual, grid, dot, Layer.term, add_zero, Finset.mul_sum, mul_assoc]

theorem last_grid (w : Column K h) (a : Blocks K h) (r : Slices K) (t : Fin h → K) :
    (∑ j, Layer.term (Layer.last (grid w a r) t j)) =
      mass (List.ofFn t) w * dot r (physical a t) := by
  unfold dot
  rw [Finset.mul_sum]
  apply Finset.sum_congr rfl
  intro j _
  have hx := Layer.last_component (grid w a r) t j Triple.x (by intros; simp [Layer.mix]; ring)
  have hy := Layer.last_component (grid w a r) t j Triple.y (by intros; simp [Layer.mix]; ring)
  have hz := Layer.last_component (grid w a r) t j Triple.z (by intros; simp [Layer.mix]; ring)
  rw [Layer.term, hx, hy, hz]
  simp only [physical, grid, mass, mul_zero, Finset.sum_const_zero, add_zero,
    Finset.sum_mul, Finset.mul_sum]
  apply Finset.sum_congr rfl
  intro i _
  apply Finset.sum_congr rfl
  intro k _
  ring

theorem complete (two : (1 : K) + 1 = 0) (w : Column K h) (a : Blocks K h)
    (r : Slices K) (t : Fin h → K) :
    Layer.read (grid w a r) t (dot r (virtual w a)) =
      mass (List.ofFn t) w * dot r (physical a t) := by
  rw [← sum_grid, Layer.read_last two, last_grid]

variable [Fintype K] [DecidableEq K]

def authenticate (w : Column K h) (a : Blocks K h) (r : Slices K) : Close K h :=
  fun t c => if c = mass (List.ofFn t) w * dot r (physical a t) then 1 else 0

def paths (w : Column K h) (a : Blocks K h) (sent : Slices K)
    (p : Slices K → Plan K (K × K) h) :=
  ∑ r, gkr (p r) (dot r sent) (authenticate w a r)

theorem sound (two : (1 : K) + 1 = 0) (w : Column K h) (a : Blocks K h) (sent : Slices K)
    (p : Slices K → Plan K (K × K) h) :
    Bound (Fintype.card K) (Fintype.card K ^ (64+h)) (1+2*h)
      (paths w a sent p) (sent ≠ virtual w a) := by
  rw [pow_add, ← Fintype.card_fin 64, ← Fintype.card_fun]
  apply Protocol.split (fun r => dot r sent = dot r (virtual w a))
  · intro wrong
    rw [one_mul]
    exact linear_bound _ _ wrong
  · intro r
    rw [← sum_grid, ← Nat.mul_one (Fintype.card K ^ h)]
    apply gkr_bound two (grid w a r) (p r) (dot r sent) (authenticate w a r) 1 0
    intro t v
    rw [authenticate, last_grid]
    constructor
    · split <;> simp
    · intro bad
      simp [bad]

end FatPointer.HashRounds.Packing
