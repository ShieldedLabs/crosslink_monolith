module
public import WhirResidual

/-! The coefficient at integer i multiplies the normalized factors for
    the one bits of i, from least to most significant. The doubling
    construction appends the entire previous table times the new factor. -/
@[expose] public section
namespace Compact.Portable.WhirFold
open FlatProtocol FlatProtocol.Algebra
set_option maxHeartbeats 1200000

def factors : List (Scalar × Scalar) → Scalar → Point
  | [],_ => []
  | (root,inv)::ns,x => mul x inv :: factors ns (mul x (x ^^^ root))

theorem factors_length (ns : List (Scalar × Scalar)) (q : Scalar) :
    (factors ns q).length = ns.length := by
  induction ns generalizing q with
  | nil => rfl
  | cons p ns ih => obtain ⟨a,b⟩ := p; simp [factors,ih]

theorem factor_order (ns : List (Scalar × Scalar)) (q : Scalar) : novel ns q = factors ns q := by
  have go (xs : List (Scalar × Scalar)) (x : Scalar) (save : Point) :
      (xs.foldl (fun (s : Scalar × Point) (b,r) =>
        (mul s.1 (s.1 ^^^ b), mul s.1 r :: s.2)) (x,save)).2.reverse =
      save.reverse ++ factors xs x := by
    induction xs generalizing x save with
    | nil => simp [factors]
    | cons p xs ih =>
      obtain ⟨a,b⟩ := p
      rw [List.foldl_cons,ih,factors,List.reverse_cons,List.append_assoc]
      rfl
  exact go ns q []

def extend (basis : Point) (x : Scalar) : Point := basis ++ basis.map (fun y => mul y x)
def table (xs : Point) := xs.foldl extend [1]

theorem table_snoc (xs : Point) (x : Scalar) :
    table (xs ++ [x]) = extend (table xs) x := by simp [table]

theorem table_size (xs : Point) : (table xs).length = 2^xs.length := by
  induction xs using List.reverseRecOn with
  | nil => rfl
  | append_singleton xs x ih => simp [table_snoc,extend,ih,pow_succ,Nat.mul_two]

def monomial (xs : Point) (i : Nat) :=
  prod (xs.zipIdx.filterMap fun (x,j) => if i.testBit j then some x else none)

theorem monomial_snoc (xs : Point) (x : Scalar) (i : Nat) :
    monomial (xs ++ [x]) i =
      if i.testBit xs.length then mul (monomial xs i) x else monomial xs i := by
  simp only [monomial,List.zipIdx_append,List.zipIdx_singleton,Nat.zero_add,
    List.filterMap_append,List.filterMap_cons, List.filterMap_nil,prod,List.foldl_append]
  cases i.testBit xs.length <;> rfl

theorem monomial_congr (xs : Point) {i j : Nat}
    (same : ∀ k < xs.length, i.testBit k = j.testBit k) :
    monomial xs i = monomial xs j := by
  induction xs using List.reverseRecOn with
  | nil => rfl
  | append_singleton xs x ih =>
    rw [monomial_snoc,monomial_snoc,same _ (by simp),ih (fun k h => same k (by simp; omega))]

theorem table_index (xs : Point) (i : Nat) (hi : i < (table xs).length) :
    (table xs)[i] = monomial xs i := by
  induction xs using List.reverseRecOn generalizing i with
  | nil =>
    have h : i = 0 := by rw [table_size] at hi; simp at hi; exact hi
    subst i
    rfl
  | append_singleton xs x ih =>
    have h := hi
    simp only [table_size,List.length_append,List.length_singleton,pow_succ] at h
    simp only [table_snoc,extend,monomial_snoc] at hi ⊢
    by_cases lt : i < 2^xs.length
    · rw [List.getElem_append_left (by simpa [table_size] using lt),ih,Nat.testBit_lt_two_pow lt]
      rfl
    · have upper : i - 2^xs.length < 2^xs.length := by omega
      have bit : i.testBit xs.length = true := by
        have e : 2^xs.length + (i-2^xs.length) = i := by omega
        conv => lhs; lhs; rw [← e]
        rw [Nat.testBit_two_pow_add_eq,Nat.testBit_lt_two_pow upper]
        rfl
      have tail : monomial xs (i-2^xs.length) = monomial xs i := by
        apply monomial_congr
        intro k hk
        have mod : i % 2^xs.length = i-2^xs.length := by
          rw [Nat.mod_eq_sub_mod (by omega), Nat.mod_eq_of_lt upper]
        rw [←mod,Nat.testBit_mod_two_pow]
        simp [hk]
      rw [List.getElem_append_right (by simp [table_size];omega),List.getElem_map,
        ih,table_size,tail,bit]
      rfl

end Compact.Portable.WhirFold
