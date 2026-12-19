module

public import Buckets
public import LinearWires
public import Mathlib.Algebra.BigOperators.Fin

@[expose] public section

/-! Honest reduction of the compression constraints, low coordinate first.
    Each active row supplies the 344 groups of 32 triples checked by
    Compression.lean. Each inactive row supplies zero, including its IV.
    Weights, selectors and challenges are arbitrary field elements. -/
namespace FatPointer.HashRounds
open Blake3

abbrev Gate := Fin 344 × Fin 32

structure Triple (K : Type) where
  x : K
  y : K
  z : K

abbrev Row (K : Type) := Gate → Triple K
abbrev Table (K : Type) (d : ℕ) := Fin (2^d) → Row K

variable {K : Type} [Field K] {d : ℕ}

def wireAt (ws : List Wire) (i : ℕ) : Wire :=
  ws[i]?.getD ⟨0, 0, 0⟩

def embed (b : Bool) : K := if b then 1 else 0

def load (ws : List Wire) : Row K := fun i =>
  let w := wireAt ws i.1
  ⟨embed (w.x.getLsbD i.2), embed (w.y.getLsbD i.2), embed (w.z.getLsbD i.2)⟩

def initial (a : Row K) : Prop :=
  a = (fun _ => ⟨0, 0, 0⟩) ∨
  ∃ input cs out, valid input cs out ∧ a = load (wires input cs out)

def outputs (a : Row K) : Prop :=
  ∀ i : Gate, 336 ≤ i.1.val → (a i).x = 0 ∧ (a i).y = 0

theorem tail_zero {n : ℕ} (p : Program n) (cs : List Word) (o : Digest) (i : ℕ) (h : n ≤ i) :
    let w := wireAt (p.wires cs o) i
    w.x = 0 ∧ w.y = 0 := by
  induction p generalizing cs i with
  | done a =>
    simp only [Program.wires, outputWires, wireAt, List.getElem?_map]
    cases (List.finRange 8)[i]? <;> exact ⟨rfl, rfl⟩
  | add x y next ih =>
    cases cs with
    | nil => exact ⟨rfl, rfl⟩
    | cons c cs =>
      cases i with
      | zero => omega
      | succ i => exact ih (x ^^^ (c <<< 1) ^^^ y) cs i (by omega)

theorem initial_outputs (a : Row K) (ok : initial a) : outputs a := by
  intro i hi
  rcases ok with rfl | ⟨input, cs, o, _, rfl⟩
  · exact ⟨rfl, rfl⟩
  · obtain ⟨hx, hy⟩ := tail_zero (schedule (rounds 7 input.message) (Blake3.initial input))
      cs o i.1 (by rw [rounds_length]; exact hi)
    simp only [load, wires, hx, hy]
    simp [embed]

def residual (w : Gate → K) (a : Row K) : K :=
  ∑ i, w i * ((a i).x * (a i).y + (a i).z)

theorem initial_zero (two : (1 : K) + 1 = 0) (w : Gate → K) (a : Row K)
    (ok : initial a) : residual w a = 0 := by
  apply Finset.sum_eq_zero
  intro i _
  rcases ok with rfl | ⟨input, cs, o, h, rfl⟩
  · simp
  · obtain ⟨_, hw⟩ := (wires_iff input cs o).mpr ((valid_iff input cs o).mp h)
    have holds : (wireAt (wires input cs o) i.1).holds := by
      unfold wireAt
      cases e : (wires input cs o)[i.1.val]? with
      | none => rfl
      | some v => exact hw v (List.mem_of_getElem? e)
    let v := wireAt (wires input cs o) i.1
    change v.x &&& v.y = v.z at holds
    change w i * (embed (v.x.getLsbD i.2) * embed (v.y.getLsbD i.2) + embed (v.z.getLsbD i.2)) = 0
    rw [← holds, BitVec.getLsbD_and]
    cases v.x.getLsbD i.2 <;> cases v.y.getLsbD i.2 <;> simp [embed, two]

def foldRow (a b : Row K) (t : K) : Row K := fun i =>
  let f (u v : K) := u + t * (u + v)
  ⟨f (a i).x (b i).x, f (a i).y (b i).y, f (a i).z (b i).z⟩

theorem fold_outputs (a b : Row K) (t : K) (ha : outputs a) (hb : outputs b) :
    outputs (foldRow a b t) := by
  intro i hi
  simp [foldRow, (ha i hi).1, (ha i hi).2, (hb i hi).1, (hb i hi).2]

/-- The native routine evaluates products on carry gates only. -/
def curvature (w : Gate → K) (a b : Row K) : K :=
  ∑ i, if i.1.val < 336 then w i * (((a i).x + (b i).x) * ((a i).y + (b i).y)) else 0

theorem curvature_eq (w : Gate → K) (a b : Row K) (ha : outputs a) (hb : outputs b) :
    curvature w a b =
      ∑ i, w i * (((a i).x + (b i).x) * ((a i).y + (b i).y)) := by
  apply Finset.sum_congr rfl
  intro i _
  split
  · rfl
  · have hi : 336 ≤ i.1.val := by omega
    simp [(ha i hi).1, (hb i hi).1]

def update (a b delta t : K) : K := a + t * (a + b) + t * (1 + t) * delta

theorem residual_fold (two : (1 : K) + 1 = 0) (w : Gate → K) (a b : Row K) (t : K)
    (ha : outputs a) (hb : outputs b) :
    residual w (foldRow a b t) =
      update (residual w a) (residual w b) (curvature w a b) t := by
  rw [curvature_eq w a b ha hb]
  simp only [residual, update, foldRow, Finset.mul_sum, ← Finset.sum_add_distrib]
  apply Finset.sum_congr rfl
  intro i _
  rw [← LinkSumcheck.fold_product two]
  unfold LinkSumcheck.step
  ring

abbrev Column (K : Type) (d : ℕ) := Fin (2^d) → K

def mass (s : List K) (a : Column K d) : K :=
  ∑ i, Wiring.eqWeight s i.val * a i

def pair {V : Type} (a : Fin (2^(d+1)) → V) (j : Fin 2) (i : Fin (2^d)) : V :=
  a (finProdFinEquiv (i, j))

theorem pair_index (i : Fin (2^d)) (j : Fin 2) :
    (finProdFinEquiv (i, j)).val = 2 * i.val + j.val := by
  rw [finProdFinEquiv_apply_val]
  exact Nat.add_comm _ _

theorem mass_pairs (r : K) (s : List K) (a : Column K (d+1)) :
    mass (r :: s) a = ∑ i, Wiring.eqWeight s i.val *
      ((1 + r) * pair a 0 i + r * pair a 1 i) := by
  refine (Equiv.sum_comp (finProdFinEquiv (m := 2^d) (n := 2))
    (fun i => Wiring.eqWeight (r :: s) i.val * a i)).symm.trans ?_
  rw [Fintype.sum_prod_type]
  apply Finset.sum_congr rfl
  intro i _
  rw [Fin.sum_univ_two]
  simp only [Wiring.eqWeight, pair_index, Fin.val_zero, Fin.val_one]
  simp [pair, show (2 * i.val + 1) % 2 = 1 by omega,
    show (2 * i.val + 1) / 2 = i.val by omega]
  ring

structure Message (K : Type) where
  c₀ : K
  c₁ : K
  c₂ : K

def message (s : List K) (a b delta : Column K d) : Message K :=
  ⟨mass s a, mass s (fun i => a i + b i + delta i), mass s delta⟩

def check (m : Message K) (r : K) := m.c₀ + r * (m.c₁ + m.c₂)
def eval (m : Message K) (t : K) := m.c₀ + t * (m.c₁ + t * m.c₂)

/-- The first round needs no stored residual values. -/
theorem first_message (s : List K) (delta : Column K d) :
    message s 0 0 delta = ⟨0, mass s delta, mass s delta⟩ := by
  simp [message, mass]

theorem message_check (two : (1 : K) + 1 = 0) (r : K) (s : List K)
    (a : Column K (d+1)) (delta : Column K d) :
    check (message s (pair a 0) (pair a 1) delta) r = mass (r :: s) a := by
  rw [mass_pairs]
  simp only [check, message, mass, Finset.mul_sum, ← Finset.sum_add_distrib]
  apply Finset.sum_congr rfl
  intro i _
  rw [← mul_add, add_assoc _ (delta i), LinkSumcheck.cancel two, add_zero]
  ring

theorem message_eval (t : K) (s : List K) (a b delta : Column K d) :
    eval (message s a b delta) t = mass s (fun i => update (a i) (b i) (delta i) t) := by
  simp only [eval, message, mass, update, Finset.mul_sum, ← Finset.sum_add_distrib]
  apply Finset.sum_congr rfl
  intro i _
  ring

/-- The argument to the terminal residual in `accepted`. -/
def folded : {k : ℕ} → Table K k → (Fin k → K) → Row K
  | 0, a, _ => a 0
  | _+1, a, t =>
    folded (fun i => foldRow (pair a 0 i) (pair a 1 i) (t 0)) (Fin.tail t)

/-- Check each factored message in transcript order and pass the
    terminal claim to the gate layer. -/
def reaches (w : Gate → K) :
    {k : ℕ} → Table K k → Column K k → (Fin k → K) → (Fin k → K) → K → K → Prop
  | 0, _, _, _, _, claim, target => claim = target
  | k+1, a, v, s, t, claim, target =>
    let delta : Column K k := fun i => curvature w (pair a 0 i) (pair a 1 i)
    let m := message (List.ofFn (Fin.tail s)) (pair v 0) (pair v 1) delta
    claim = check m (s 0) ∧
      reaches w (fun i => foldRow (pair a 0 i) (pair a 1 i) (t 0))
        (fun i => update (pair v 0 i) (pair v 1 i) (delta i) (t 0))
        (Fin.tail s) (Fin.tail t) (eval m (t 0)) target

def accepted (w : Gate → K) (a : Table K d) (v : Column K d) (s t : Fin d → K) (c : K) :=
  reaches w a v s t c (residual w (folded a t))

theorem all_rounds (two : (1 : K) + 1 = 0) (w : Gate → K)
    (a : Table K d) (v : Column K d) (s t : Fin d → K)
    (hout : ∀ i, outputs (a i)) (hv : ∀ i, v i = residual w (a i)) :
    accepted w a v s t (mass (List.ofFn s) v) := by
  induction d with
  | zero =>
    simp [accepted, reaches, folded, mass, Wiring.eqWeight, hv]
  | succ k ih =>
    rw [accepted, reaches, folded]
    dsimp only
    constructor
    · rw [message_check two, List.ofFn_succ]
      rfl
    · rw [message_eval]
      apply ih
      · intro i
        exact fold_outputs _ _ _ (hout _) (hout _)
      · intro i
        have values (j : Fin 2) : pair v j i = residual w (pair a j i) := hv _
        rw [values, values]
        exact (residual_fold two w _ _ _ (hout _) (hout _)).symm

/-- Completeness on valid compressions and zero rows, for any choices of
    weights, selectors and challenges. This is a statement about the field
    table. It ends at the residual of the folded triples, before GKR. -/
theorem complete (two : (1 : K) + 1 = 0) (w : Gate → K) (a : Table K d)
    (s t : Fin d → K) (h : ∀ i, initial (a i)) : accepted w a 0 s t 0 := by
  have ok := all_rounds two w a 0 s t (fun i => initial_outputs _ (h i))
    (fun i => (initial_zero two w _ (h i)).symm)
  simpa [mass] using ok

end FatPointer.HashRounds
