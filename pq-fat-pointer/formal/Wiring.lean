module

public import Mathlib.Algebra.Order.Ring.NNRat
public import Mathlib.Algebra.Order.Field.Rat
public import Mathlib.Algebra.MvPolynomial.SchwartzZippel
public import Mathlib.Algebra.BigOperators.Ring.Finset
public import Mathlib.Data.Fintype.BigOperators
public import Mathlib.Tactic.Ring

@[expose] public section

/-!
Algebra of the two sinks in `engine/src/flat/wiring.rs`. Each element of
a multiword copy is a separate instruction. Rows can index a single
signature or a whole batch. This concerns the sinks for a common schedule,
not the generation of that schedule from BLINCS keys and path digests.
-/
namespace FatPointer.Wiring

abbrev Col := Fin 18
abbrev Lane := Fin 4

def output (k : Lane) : Col := ⟨14 + k.val, by omega⟩

variable {F : Type} [CommSemiring F] {n : ℕ}

inductive Wire (F : Type) (n : ℕ) where
  | fix (row : Fin n) (col : Col) (value : F)
  | copy (row : Fin n) (col : Col) (source : Fin n) (lane : Lane)

def hit {m : ℕ} (i j : Fin m) : F := if i = j then 1 else 0

private theorem pick {m : ℕ} (f : Fin m → F) (j : Fin m) (c : F) :
    (∑ i, f i * (hit i j * c)) = f j * c := by
  simp [hit, ite_mul, mul_ite]

/-- The dense sink builds the matrix supplied to the prover's sumcheck. -/
structure Dense (F : Type) (n : ℕ) where
  constant : F
  matrix : Fin n → Col → F

def dense (r : Fin n → F) (c : Col → F) : List (Wire F n) → Dense F n
  | [] => ⟨0, fun _ _ => 0⟩
  | .fix i j v :: xs =>
    let d := dense r c xs
    let w := r i * c j
    ⟨w * v + d.constant, fun a b => hit a i * (hit b j * w) + d.matrix a b⟩
  | .copy i j s k :: xs =>
    let d := dense r c xs
    let w := r i * c j
    ⟨d.constant, fun a b => hit a i * (hit b j * w) +
      hit a s * (hit b (output k) * w) + d.matrix a b⟩

def project (d : Dense F n) (e : Fin n → F) (b : Col) : F :=
  ∑ a, e a * d.matrix a b

/-- The verifier accumulates by destination column. Each copy also
contributes to an output lane, using the source's evaluation weight. -/
structure Stream (F : Type) where
  fixed : Col → F
  own : Col → F
  copies : Lane → Col → F

def stream (r e : Fin n → F) : List (Wire F n) → Stream F
  | [] => ⟨fun _ => 0, fun _ => 0, fun _ _ => 0⟩
  | .fix i j v :: xs =>
    let d := stream r e xs
    ⟨fun b => hit b j * (r i * v) + d.fixed b,
     fun b => hit b j * (r i * e i) + d.own b, d.copies⟩
  | .copy i j s k :: xs =>
    let d := stream r e xs
    ⟨d.fixed, fun b => hit b j * (r i * e i) + d.own b,
     fun l b => hit l k * (hit b j * (r i * e s)) + d.copies l b⟩

def dot (x y : Col → F) : F := ∑ b, x b * y b

def finish (d : Stream F) (c : Col → F) (b : Col) : F :=
  c b * d.own b + ∑ k, hit b (output k) * dot c (d.copies k)

theorem constant_eq (r e : Fin n → F) (c : Col → F) (xs : List (Wire F n)) :
    dot c (stream r e xs).fixed = (dense r c xs).constant := by
  induction xs with
  | nil => simp [dot, stream, dense]
  | cons w xs ih =>
    cases w with
    | fix i j v =>
      simp only [stream, dense, dot, mul_add, Finset.sum_add_distrib, pick] at *
      rw [ih]
      ring
    | copy => exact ih

private theorem copy_pick (c : Col → F) (b j : Col) (k : Lane) (v : F) :
    (∑ l : Lane, hit b (output l) * (∑ a, c a * (hit l k * (hit a j * v)))) =
      hit b (output k) * (c j * v) := by
  simp [hit, ite_mul, mul_ite]

theorem weight_eq (r e : Fin n → F) (c : Col → F) (xs : List (Wire F n)) (b : Col) :
    finish (stream r e xs) c b = project (dense r c xs) e b := by
  induction xs with
  | nil => simp [finish, stream, project, dense, dot]
  | cons w xs ih =>
    cases w with
    | fix i j v =>
      simp only [finish, stream, project, dense, mul_add, Finset.sum_add_distrib, pick] at *
      rw [add_assoc, ih]
      by_cases h : b = j <;> simp [hit, h]; ring
    | copy i j s k =>
      simp only [finish, stream, project, dense, dot, mul_add, Finset.sum_add_distrib, pick,
        copy_pick] at *
      rw [← ih]
      by_cases h : b = j
      · subst b
        simp only [hit, ite_true]
        ring
      · rw [show hit (F := F) b j = 0 by simp [hit, h]]
        ring

/-- Equality basis at a Boolean row index, low coordinate first. -/
def eqWeight : List F → ℕ → F
  | [], _ => 1
  | x :: xs, i =>
    (if i % 2 = 0 then 1 + x else x) * eqWeight xs (i / 2)

/-- Splitting the equality basis across low and high coordinates preserves
every entry, even for an index on either side of a tile boundary. -/
theorem eqWeight_append (lo hi : List F) (i : ℕ) :
    eqWeight (lo ++ hi) i =
      eqWeight hi (i / 2 ^ lo.length) * eqWeight lo (i % 2 ^ lo.length) := by
  induction lo generalizing i with
  | nil => simp [eqWeight]
  | cons x xs ih =>
    simp only [List.cons_append, List.length_cons, pow_succ', eqWeight, ih,
      Nat.mod_mul_right_div_self, Nat.mod_mul_right_mod, Nat.div_div_eq_div_mul]
    ring

/-- The two arrays used by Weights.at, for an arbitrary global index. -/
def tiled (xs : List F) (i : ℕ) : F :=
  eqWeight (xs.drop 10) (i / 1024) * eqWeight (xs.take 10) (i % 1024)

theorem tiled_correct (xs : List F) (h : 10 ≤ xs.length) (i : ℕ) :
    tiled xs i = eqWeight xs i := by
  have split := eqWeight_append (xs.take 10) (xs.drop 10) i
  rw [List.take_append_drop, List.length_take_of_le h] at split
  exact split.symm

/-- This is the verifier's wiring result for one signature at any offset.
The output is the exact constant and each of the 18 weights of the dense
matrix evaluated at the verifier point. -/
theorem evaluate_correct (offset : ℕ) (r e : List F)
    (hr : 10 ≤ r.length) (he : 10 ≤ e.length)
    (c : Col → F) (xs : List (Wire F 561)) :
    let row := fun i : Fin 561 => offset + i.val
    let s := stream (tiled r ∘ row) (tiled e ∘ row) xs
    let d := dense (eqWeight r ∘ row) c xs
    dot c s.fixed = d.constant ∧ finish s c = project d (eqWeight e ∘ row) := by
  have r' : tiled r = eqWeight r := funext (tiled_correct r hr)
  have e' : tiled e = eqWeight e := funext (tiled_correct e he)
  rw [r', e']
  exact ⟨constant_eq .., funext (weight_eq _ _ _ _)⟩

/-- The dense relation that the wiring sumcheck batches. -/
def check (r : Fin n → F) (c : Col → F) (xs : List (Wire F n))
    (trace : Fin n → Col → F) : F :=
  (dense r c xs).constant + ∑ a, dot (trace a) ((dense r c xs).matrix a)

def Wire.row : Wire F n → Fin n
  | .fix i _ _ | .copy i _ _ _ => i

def Wire.col : Wire F n → Col
  | .fix _ j _ | .copy _ j _ _ => j

def Wire.expected (w : Wire F n) (trace : Fin n → Col → F) : F :=
  match w with
  | .fix _ _ v => v
  | .copy _ _ i k => trace i (output k)

def Wire.error (w : Wire F n) (trace : Fin n → Col → F) : F :=
  trace w.row w.col + w.expected trace

private theorem check_cons (r : Fin n → F) (c : Col → F) (w : Wire F n)
    (xs : List (Wire F n)) (trace : Fin n → Col → F) :
    check r c (w :: xs) trace =
    r w.row * c w.col * w.error trace + check r c xs trace := by
  cases w <;> simp [check, dot, dense, Wire.row, Wire.col, Wire.error,
    Wire.expected, hit, mul_add, Finset.sum_add_distrib, mul_ite, ite_mul] <;> ring

/-- A well-formed schedule assigns at most one equality to a given
destination cell. Source cells can feed any number of destinations. -/
def Distinct (xs : List (Wire F n)) : Prop :=
  xs.Pairwise (fun x y => x.row ≠ y.row ∨ x.col ≠ y.col)

def Satisfies (xs : List (Wire F n)) (trace : Fin n → Col → F) : Prop :=
  ∀ w ∈ xs, trace w.row w.col = w.expected trace

/-- The check vanishes identically on valid traces in characteristic two. -/
theorem complete (charTwo : ∀ a : F, a + a = 0)
    (xs : List (Wire F n)) (trace : Fin n → Col → F)
    (valid : Satisfies xs trace) (r : Fin n → F) (c : Col → F) :
    check r c xs trace = 0 := by
  induction xs with
  | nil => simp [check, dense, dot]
  | cons w xs ih =>
    rw [check_cons, ih (fun v hv => valid v (List.mem_cons_of_mem _ hv))]
    simp [Wire.error, valid w List.mem_cons_self, charTwo]

private theorem outside (w : Wire F n) (xs : List (Wire F n))
    (trace : Fin n → Col → F)
    (free : ∀ v ∈ xs, w.row ≠ v.row ∨ w.col ≠ v.col) :
    check (hit w.row) (hit w.col) xs trace = 0 := by
  induction xs with
  | nil => simp [check, dense, dot]
  | cons v xs ih =>
    rw [check_cons, ih (fun u hu => free u (List.mem_cons_of_mem _ hu))]
    rcases free v List.mem_cons_self with h | h <;> simp [hit, h]

/-- If a distinct schedule has any violated wire, the check is nonzero
on at least one pair of Boolean selectors. This is a separation result.
Bounding the error of sampling a random challenge needs a separate argument. -/
theorem sound (charTwo : ∀ a : F, a + a = 0)
    (xs : List (Wire F n)) (trace : Fin n → Col → F) (unique : Distinct xs)
    (zero : ∀ i j, check (hit i) (hit j) xs trace = 0) :
    Satisfies xs trace := by
  induction xs with
  | nil => simp [Satisfies]
  | cons w xs ih =>
    obtain ⟨free, tail⟩ := List.pairwise_cons.mp unique
    have err : w.error trace = 0 := by
      have h := zero w.row w.col
      rw [check_cons, outside w xs trace free] at h
      simpa [hit] using h
    have rest : Satisfies xs trace := ih tail (by
      intro i j
      simpa [check_cons, err] using zero i j)
    intro v hv
    rcases List.mem_cons.mp hv with rfl | h
    · unfold Wire.error at err
      calc
        _ = (trace v.row v.col + v.expected trace) + v.expected trace := by
          rw [add_assoc, charTwo, add_zero]
        _ = _ := by rw [err, zero_add]
    · exact rest v h

theorem check_iff (charTwo : ∀ a : F, a + a = 0)
    (xs : List (Wire F n)) (trace : Fin n → Col → F) (unique : Distinct xs) :
    (∀ r c, check r c xs trace = 0) ↔ Satisfies xs trace :=
  ⟨fun h => sound charTwo xs trace unique (fun i j => h (hit i) (hit j)),
   fun h => complete charTwo xs trace h⟩

open MvPolynomial

section Polynomial
variable {K : Type} [CommRing K] [IsDomain K] {d : ℕ}

def selector : (d : ℕ) → ℕ → Fin d → K
  | 0, _ => Fin.elim0
  | k+1, i => Fin.cons (if i % 2 = 0 then 0 else 1) (selector k (i / 2))

omit [IsDomain K] in
theorem isolate (charTwo : ∀ a : K, a + a = 0) (d i j : ℕ)
    (hi : i < 2 ^ d) (hj : j < 2 ^ d) :
    eqWeight (List.ofFn (selector (K := K) d i)) j = if i = j then 1 else 0 := by
  induction d generalizing i j with
  | zero =>
    have h : i = j := by simp only [pow_zero] at hi hj; omega
    simp [h, selector, eqWeight]
  | succ d ih =>
    rw [pow_succ] at hi hj
    simp only [selector, List.ofFn_succ, Fin.cons_zero, Fin.cons_succ, eqWeight,
      ih (i / 2) (j / 2) (by omega) (by omega)]
    split_ifs <;> first | omega | simp [charTwo]

theorem weight_degree (vars : List (Fin d)) (i : ℕ) :
    (eqWeight (vars.map (X (R := K))) i).totalDegree ≤ vars.length := by
  induction vars generalizing i with
  | nil => simp [eqWeight]
  | cons j xs ih =>
    rw [List.map_cons, eqWeight, List.length_cons]
    refine (totalDegree_mul _ _).trans ?_
    rw [Nat.add_comm xs.length]
    refine Nat.add_le_add ?_ (ih _)
    split
    · exact (totalDegree_add _ _).trans (by simp)
    · simp

omit [IsDomain K] in
theorem eval_weight (z : Fin d → K) (vars : List (Fin d)) (i : ℕ) :
    eval z (eqWeight (vars.map X) i) = eqWeight (vars.map z) i := by
  induction vars generalizing i with
  | nil => simp [eqWeight]
  | cons j xs ih => simp [eqWeight, apply_ite (eval z), ih]

noncomputable def batchPoly (d : ℕ) (trace : Fin n → Col → K) :
    List (Wire K n) → MvPolynomial (Fin (d + 18)) K
  | [] => 0
  | w :: xs =>
    let row := eqWeight ((List.ofFn (Fin.castAdd 18 : Fin d → _)).map X) w.row.val
    row * X (Fin.natAdd d w.col) * C (w.error trace) + batchPoly d trace xs

theorem batch_degree (d : ℕ) (trace : Fin n → Col → K) (xs : List (Wire K n)) :
    (batchPoly d trace xs).totalDegree ≤ d + 1 := by
  induction xs with
  | nil => simp [batchPoly]
  | cons w xs ih =>
    rw [batchPoly]
    refine (totalDegree_add _ _).trans (max_le ?_ ih)
    refine (totalDegree_mul _ _).trans ?_
    rw [totalDegree_C, Nat.add_zero]
    refine (totalDegree_mul _ _).trans ?_
    rw [totalDegree_X]
    apply Nat.add_le_add_right
    simpa using weight_degree (K := K) (List.ofFn (Fin.castAdd 18 : Fin d → _)) w.row.val

omit [IsDomain K] in
theorem eval_batch (z : Fin (d + 18) → K) (trace : Fin n → Col → K) (xs : List (Wire K n)) :
    eval z (batchPoly d trace xs) =
      check (fun i => eqWeight (List.ofFn (z ∘ Fin.castAdd 18 : Fin d → K)) i.val)
        (z ∘ Fin.natAdd d) xs trace := by
  induction xs with
  | nil => simp [batchPoly, check, dot, dense]
  | cons w xs ih =>
    rw [batchPoly, check_cons]
    simp only [map_add, map_mul, eval_weight, eval_X, eval_C, ih, Function.comp_apply]
    rw [List.map_ofFn]


omit [IsDomain K] in
theorem batch_ne_zero (charTwo : ∀ a : K, a + a = 0)
    (trace : Fin n → Col → K) (xs : List (Wire K n)) (unique : Distinct xs)
    (bad : ¬ Satisfies xs trace) (enough : n ≤ 2 ^ d) :
    batchPoly d trace xs ≠ 0 := by
  intro h
  apply bad
  apply sound charTwo xs trace unique
  intro i j
  let z : Fin (d+18) → K := Fin.addCases (selector d i.val) (hit j)
  have hrow : (z ∘ Fin.castAdd 18 : Fin d → K) = selector d i.val := by
    funext k
    simp [z]
  have hcol : (z ∘ Fin.natAdd d : Col → K) = hit j := by
    funext k
    simp [z]
  have hsel : (fun k : Fin n => eqWeight (List.ofFn (selector (K := K) d i.val)) k.val)
      = hit i := by
    funext k
    rw [isolate charTwo d _ _ (lt_of_lt_of_le i.isLt enough) (lt_of_lt_of_le k.isLt enough)]
    simp [hit, Fin.ext_iff]
  have hz := eval_batch z trace xs
  rw [h, map_zero, hrow, hcol, hsel] at hz
  exact hz.symm

/-- A fixed erroneous trace evades the aggregated wiring check on at most
`(d+1)/|S|` of independent uniform challenge tuples over a nonempty set S.
The first d coordinates select rows multilinearly. The last 18 are the
independent column challenges. This is a single batching step, before
sumcheck. It does not model the Fiat–Shamir transcript. -/
theorem batching_error [DecidableEq K] (charTwo : ∀ a : K, a + a = 0)
    (trace : Fin n → Col → K) (xs : List (Wire K n)) (unique : Distinct xs)
    (bad : ¬ Satisfies xs trace) (enough : n ≤ 2 ^ d) (S : Finset K) :
    let points := Fintype.piFinset (fun _ : Fin (d + 18) => S)
    let passes := fun z : Fin (d + 18) → K =>
      check (fun i => eqWeight (List.ofFn (z ∘ Fin.castAdd 18 : Fin d → K)) i.val)
        (z ∘ Fin.natAdd d) xs trace = 0
    (points.filter passes).card / (S.card ^ (d + 18) : ℚ≥0) ≤ ((d + 1 : ℕ) : ℚ≥0) / S.card := by
  have hz := schwartz_zippel_totalDegree (batch_ne_zero charTwo trace xs unique bad enough) S
  simp only [eval_batch] at hz
  exact hz.trans (div_le_div_of_nonneg_right (Nat.cast_le.mpr (batch_degree d trace xs))
    bot_le)

/-- The residual with a single challenge vector in the order sampled by
the verifier. A zero value means the claimed constant is correct. -/
def aggregate (z : Fin (d + 18) → K) (xs : List (Wire K n))
    (trace : Fin n → Col → K) : K :=
  check (fun i => eqWeight (List.ofFn (z ∘ Fin.castAdd 18 : Fin d → K)) i.val)
    (z ∘ Fin.natAdd d) xs trace

/-- The same bound over the whole field, without division. -/
theorem batching_count [DecidableEq K] [Fintype K] (charTwo : ∀ a : K, a + a = 0)
    (trace : Fin n → Col → K) (xs : List (Wire K n)) (unique : Distinct xs)
    (bad : ¬ Satisfies xs trace) (enough : n ≤ 2 ^ d) :
    (Finset.univ.filter (fun z : Fin (d + 18) → K => aggregate z xs trace = 0)).card *
      Fintype.card K ≤ (d + 1) * Fintype.card K ^ (d + 18) := by
  have hz := batching_error charTwo trace xs unique bad enough Finset.univ
  simp only [Fintype.piFinset_univ, Finset.card_univ] at hz
  have pos : 0 < (Fintype.card K : ℚ≥0) := Nat.cast_pos.mpr Fintype.card_pos
  apply (Nat.cast_le (α := ℚ≥0)).mp
  rw [Nat.cast_mul, Nat.cast_mul, Nat.cast_pow]
  exact (div_le_div_iff₀ (pow_pos pos _) pos).mp hz

end Polynomial
end FatPointer.Wiring
