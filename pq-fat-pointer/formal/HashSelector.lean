module

public import HashRounds

@[expose] public section

/-! IV selection and the projection of a zero-padded BLAKE3 witness.
    The calls are folded low coordinate first. The IV is present on
    every real call, and absent on every padding row. -/
namespace FatPointer.HashRounds

variable {K : Type} [Field K] {d : ℕ}

/-- A prefix of ones, the current boundary value and a suffix of zeros. -/
def boundary (n : ℕ) (v : K) (i : ℕ) : K :=
  if i < n then 1 else if i = n then v else 0

def advance (n : ℕ) (v x : K) :=
  if n % 2 = 0 then (1 + x) * v else 1 + x + x * v

theorem boundary_fold (two : (1 : K) + 1 = 0) (n i : ℕ) (v x : K) :
    (1 + x) * boundary n v (2 * i) + x * boundary n v (2 * i + 1) =
      boundary (n / 2) (advance n v x) i := by
  rcases lt_trichotomy i (n / 2) with h|h|h
  · simp [boundary, h, show 2 * i < n by omega, show 2 * i + 1 < n by omega,
      add_assoc, LinkSumcheck.cancel two]
  · by_cases even : n % 2 = 0
    · simp [boundary, advance, even, h, show 2 * (n / 2) = n by omega]
    · simp [boundary, advance, even, h, show 2 * (n / 2) < n by omega,
        show 2 * (n / 2) + 1 = n by omega]
  · simp [boundary, show ¬ i < n / 2 by omega, show i ≠ n / 2 by omega,
      show ¬ 2 * i < n by omega, show 2 * i ≠ n by omega,
      show ¬ 2 * i + 1 < n by omega, show 2 * i + 1 ≠ n by omega]

/-- Read one low bit of n per coordinate, without constructing the table. -/
def scan : List K → ℕ → K → K
  | [], _, v => v
  | x :: xs, n, v => scan xs (n / 2) (advance n v x)

theorem scan_mass (two : (1 : K) + 1 = 0) (n : ℕ) (v : K) (t : Fin d → K) :
    mass (List.ofFn t) (d := d) (fun i => boundary n v i.val) =
      if n < 2^d then scan (List.ofFn t) n v else 1 := by
  induction d generalizing n v with
  | zero =>
    cases n <;> simp [boundary, mass, Wiring.eqWeight, scan]
  | succ d ih =>
    rw [List.ofFn_succ, mass_pairs, scan]
    have lt : n < 2^(d + 1) ↔ n / 2 < 2^d := by rw [pow_succ]; omega
    simp only [lt]
    rw [← ih]
    unfold mass
    apply Finset.sum_congr rfl
    intro i _
    have idx (j : Fin 2) :
        pair (d := d) (fun a => boundary n v a.val) j i = boundary n v (2 * i.val + j.val) :=
      congrArg (boundary n v) (pair_index i j)
    rw [idx, idx]
    exact congrArg (_ * ·) (boundary_fold two n i.val v (t 0))

/-- `flat::active_weight`, including the all-active shortcut. -/
def activeWeight (t : List K) (n : ℕ) : K :=
  if n = 2^t.length then 1 else scan t n 0

theorem active_mass (two : (1 : K) + 1 = 0) (n : ℕ) (h : n ≤ 2^d) (t : Fin d → K) :
    mass (List.ofFn t) (d := d) (fun i => if i.val < n then 1 else 0) =
      activeWeight (List.ofFn t) n := by
  have a := scan_mass two n 0 t
  rcases h.eq_or_lt with eq|lt
  · simpa [boundary, eq, activeWeight] using a
  · simpa [boundary, lt, activeWeight, lt.ne] using a

theorem field_component (a : Table K d) (t : Fin d → K) (g : Gate)
    (f : Triple K → K)
    (lin : ∀ (u v : Row K) (x : K), f (foldRow u v x g) =
      (1 + x) * f (u g) + x * f (v g)) :
    f (folded a t g) = mass (List.ofFn t) (d := d) (fun i => f (a i g)) := by
  induction d with
  | zero => simp [folded, mass, Wiring.eqWeight]
  | succ d ih =>
    rw [folded, ih, List.ofFn_succ, mass_pairs]
    unfold mass
    apply Finset.sum_congr rfl
    intro i _
    exact congrArg (_ * ·) (lin (pair a 0 i) (pair a 1 i) (t 0))

/-- Each wire is linear in the input, output and carry bits together
    with one IV selector. There are 36 + 336 words of 32 bits each. -/
abbrev BitIndex := Fin 11904

structure Form (K : Type) where
  coeff : BitIndex → K
  iv : K

def Form.value (l : Form K) (q : BitIndex → K) (active : K) : K :=
  (∑ j, l.coeff j * q j) + l.iv * active

def foldBits (q : Fin (2^d) → BitIndex → K) (t : Fin d → K) : BitIndex → K :=
  fun j => mass (List.ofFn t) (d := d) (fun i => q i j)

/-- Evaluating a wire after the fold uses the active weight exactly once. -/
theorem form_mass (two : (1 : K) + 1 = 0) (n : ℕ) (h : n ≤ 2^d)
    (q : Fin (2^d) → BitIndex → K) (t : Fin d → K) (l : Form K) :
    mass (List.ofFn t) (d := d) (fun i => l.value (q i) (if i.val < n then 1 else 0)) =
      l.value (foldBits q t) (activeWeight (List.ofFn t) n) := by
  rw [← active_mass two n h t]
  simp only [Form.value, foldBits, mass, mul_add, Finset.mul_sum, Finset.sum_add_distrib]
  refine congrArg₂ (· + ·) ?_ ?_
  · rw [Finset.sum_comm]
    apply Finset.sum_congr rfl
    intro j _
    apply Finset.sum_congr rfl
    intro i _
    ring
  · apply Finset.sum_congr rfl
    intro i _
    ring

def evaluate (m : Gate → Triple (Form K)) (q : BitIndex → K) (v : K) : Row K :=
  fun g => ⟨(m g).x.value q v, (m g).y.value q v, (m g).z.value q v⟩

/-- Given the per-call wire formulas, the terminal row is their evaluation
    on the 11,904 folded bits and the IV selector computed by the verifier. -/
theorem projection (two : (1 : K) + 1 = 0) (n : ℕ) (h : n ≤ 2^d)
    (a : Table K d) (q : Fin (2^d) → BitIndex → K)
    (t : Fin d → K) (m : Gate → Triple (Form K))
    (rows : ∀ i, a i = evaluate m (q i) (if i.val < n then 1 else 0)) :
    folded a t = evaluate m (foldBits q t) (activeWeight (List.ofFn t) n) := by
  funext g
  have hx := field_component a t g Triple.x (by intros; simp [foldRow]; ring)
  have hy := field_component a t g Triple.y (by intros; simp [foldRow]; ring)
  have hz := field_component a t g Triple.z (by intros; simp [foldRow]; ring)
  simp only [rows, evaluate, form_mass two n h] at hx hy hz
  have hxyz := congr (congrArg₂ Triple.mk hx hy) hz
  exact hxyz

end FatPointer.HashRounds
