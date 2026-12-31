module
public import RustField.BaseCorrect
@[expose] public section
namespace ScalarBridge
open Aeneas Aeneas.Std Result RustField FlatProtocol FlatProtocol.Algebra

noncomputable section

theorem times_scalar (a b : E) :
    scalar (times a b) = Algebra.mul (scalar a) (scalar b) := times_eq base_correct a b

def zero : E := ⟨0#u64, 0#u64, 0#u64⟩
def one : E := ⟨1#u64, 0#u64, 0#u64⟩

theorem zero_scalar : scalar zero = 0 := rfl
theorem one_scalar : scalar one = 1 := rfl

theorem lane_comm (a b i j : ℕ) : lane a b i j = lane b a j i := by
  unfold lane
  rw [Nat.mul_comm]

theorem low_comm (a b : ℕ) : lowBits a b = lowBits b a := by
  unfold lowBits
  simp only [lane_comm a b]
  congr 1 <;> ac_rfl

theorem low_swap (x y z : U64) (h : field.clmul_low x y = ok z) :
    field.clmul_low y x = ok z := by
  obtain ⟨w,hw⟩ := low_total y x
  rw [hw, UScalar.eq_of_val_eq ((low_eq _ _ _ hw).trans ((low_comm _ _).trans (low_eq _ _ _ h).symm))]

theorem product_comm (a b : U64) : product a b = product b a := by
  obtain ⟨lo,hl⟩ := low_total a b
  obtain ⟨hi,hh⟩ := low_total (rev a) (rev b)
  rw [joined_ok a b lo hi hl hh, joined_ok b a lo hi (low_swap _ _ _ hl) (low_swap _ _ _ hh)]

theorem times_comm (a b : E) : times a b = times b a := by
  unfold times
  rw [product_comm a.c0, product_comm a.c1, product_comm a.c2,
    product_comm (a.c0 ^^^ a.c1), product_comm (a.c0 ^^^ a.c2), product_comm (a.c1 ^^^ a.c2)]

theorem cl_zero (x n : ℕ) : cl x 0 n = 0 := by
  induction n with
  | zero => simp [cl]
  | succ n ih => simp [cl,ih]

theorem product_zero (x : U64) : product x 0#u64 = 0#u128 := by
  apply UScalar.eq_of_val_eq
  change (product x 0#u64).bv.toNat = 0
  rw [product_eq, show (0#u64 : U64).val = 0 by rfl, cl_zero]
  rfl

theorem times_zero (x : E) : times x zero = zero := by
  have z : (0#u64 : U64) ^^^ 0#u64 = 0#u64 := rfl
  simp only [zero, times, z, product_zero]
  rfl

theorem poly3 (a b c t : E) :
    scalar (plus a (times t (plus b (times t c)))) =
      poly [scalar a, scalar b, scalar c] (scalar t) := by
  have ht : Algebra.mul (scalar t) 0 = 0 := by
    rw [← zero_scalar, ← times_scalar, times_zero]
  simp only [plus_eq, times_scalar, poly, List.foldr_cons, List.foldr_nil, ht, Nat.xor_zero]

/-- Finite arithmetic corresponding to the pairwise product sum. -/
def dotWords (xs ys : List E) := (List.zipWith times xs ys).foldl plus zero

theorem dot_correct (xs ys : List E) :
    scalar (dotWords xs ys) = dot (xs.map scalar) (ys.map scalar) := by
  have hz : (List.zipWith times xs ys).map scalar =
      List.zipWith Algebra.mul (xs.map scalar) (ys.map scalar) := by
    induction xs generalizing ys with
    | nil => simp
    | cons a xs ih =>
      cases ys <;> simp [times_scalar, ih]
  rw [dotWords, sum_eq, zero_scalar, hz]
  rfl

theorem prod_eq (xs : List E) (acc : E) :
    scalar (xs.foldl times acc) = (xs.map scalar).foldl Algebra.mul (scalar acc) := by
  induction xs generalizing acc with
  | nil => rfl
  | cons x xs ih => rw [List.foldl_cons, ih, times_scalar, List.map_cons, List.foldl_cons]

theorem prod_extracted (xs : List E) :
    ∃ r, xs.foldlM RustField.mul one = ok r ∧ scalar r = prod (xs.map scalar) := by
  refine ⟨xs.foldl times one, ?_, prod_eq xs one⟩
  generalize one = acc
  induction xs generalizing acc with
  | nil => rfl
  | cons x xs ih =>
    rw [List.foldlM_cons, List.foldl_cons, mul_ok]
    exact (Aeneas.Std.bind_ok _ _).trans (ih _)

def eqWords (xs ys : List E) :=
  (List.zipWith (fun x y => plus (plus one x) y) xs ys).foldl times one

theorem eq_correct (xs ys : List E) :
    scalar (eqWords xs ys) = Algebra.eq (xs.map scalar) (ys.map scalar) := by
  have hz : (List.zipWith (fun x y => plus (plus one x) y) xs ys).map scalar =
      List.zipWith (fun x y => 1 ^^^ x ^^^ y) (xs.map scalar) (ys.map scalar) := by
    induction xs generalizing ys with
    | nil => simp
    | cons a xs ih =>
      cases ys <;> simp [plus_eq, one_scalar, ih]
  rw [eqWords, prod_eq, one_scalar, hz]
  rfl

def horner (xs : List E) (t : E) :=
  xs.reverse.foldl (fun acc c => plus (times acc t) c) zero

theorem horner_correct (xs : List E) (t : E) :
    scalar (horner xs t) = poly (xs.map scalar) (scalar t) := by
  rw [horner, List.foldl_reverse, poly]
  induction xs with
  | nil => rw [List.foldr_nil, zero_scalar, List.map_nil, List.foldr_nil]
  | cons a xs ih =>
    rw [List.foldr_cons, plus_eq, times_comm _ t, times_scalar, ih, Nat.xor_comm,
        List.map_cons, List.foldr_cons]

structure Message where
  a : E
  c : E
  t : E

def decoded (m : Message) : Round := ⟨scalar m.a, scalar m.c, scalar m.t⟩

def roundStep (s : E) (m : Message) :=
  plus m.a (times m.t (plus (plus s m.c) (times m.t m.c)))

theorem fold_correct (rs : List Message) (s : E) :
    scalar (rs.foldl roundStep s) = fold (rs.map decoded) (scalar s) := by
  induction rs generalizing s with
  | nil => rfl
  | cons m rs ih =>
    rw [List.foldl_cons, ih, roundStep, poly3, plus_eq]
    rfl

end
end ScalarBridge
