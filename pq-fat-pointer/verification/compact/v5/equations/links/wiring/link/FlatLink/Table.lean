module
public import RustField.EqTable
@[expose] public section

namespace FlatLink
open ScalarBridge FlatProtocol FlatProtocol.Algebra
noncomputable section

/-- A multiplication reads exactly three limbs. This makes the statement
well-defined even for unbounded natural numbers in synthetic event lists. -/
theorem times_raw (x y : Nat) : scalar (times (ofScalar x) (ofScalar y)) = mul x y := by
  rw [times_scalar]
  simp only [mul, limb0, limb1, limb2]
  rfl

theorem mul_comm_raw (x y : Nat) : mul x y = mul y x := by
  rw [← times_raw, times_comm, times_raw]

theorem mul_zero_raw (x : Nat) : mul x 0 = 0 := by
  rw [← times_raw, show ofScalar 0 = zero by rfl, times_zero]
  rfl

theorem cast_xor (x y : Nat) :
    ofScalar (x ^^^ y) = plus (ofScalar x) (ofScalar y) := by
  apply extE
  all_goals
    simp only [ofScalar,plus,Aeneas.Std.UScalar.val,Aeneas.Std.UScalar.bv_xor,Nat.shiftRight_xor_distrib]
    apply congrArg BitVec.toNat
    exact BitVec.ofNat_xor ..

theorem raw_prod (qs : Point) (acc : E) :
    scalar ((qs.map ofScalar).foldl times acc) =
      qs.foldl mul (scalar acc) := by
  induction qs generalizing acc with
  | nil => rfl
  | cons q qs ih =>
    rw [List.map_cons,List.foldl_cons,List.foldl_cons,ih,← times_raw (scalar acc) q,ofScalar_scalar]

theorem raw_eq (p q : Point) :
    scalar (eqWords (p.map ofScalar) (q.map ofScalar)) = Algebra.eq p q := by
  have hz : List.zipWith (fun x y => plus (plus one x) y) (p.map ofScalar) (q.map ofScalar) =
      (List.zipWith (fun x y => 1 ^^^ x ^^^ y) p q).map ofScalar := by
    induction p generalizing q with
    | nil => simp
    | cons x xs ih =>
      cases q <;> simp only [List.map_nil,List.map_cons,List.zipWith_nil_right,List.zipWith_cons_cons,
        cast_xor,ih]
      rfl
  rw [eqWords,hz,raw_prod,one_scalar]
  rfl

def table (p : Point) : Point := (weights (p.map ofScalar)).map scalar

theorem table_length (p : Point) : (table p).length = 2^p.length := by
  simp [table,weights_length]

theorem table_entry (p : Point) (i : Nat) (hi : i < (table p).length) :
    (table p)[i] = atIndex p i := by
  unfold table at hi ⊢
  rw [List.getElem_map,weights_get,List.length_map,atIndex,← raw_eq,← bits_map,
    List.map_map]
  have h : ofScalar ∘ scalar = id := funext ofScalar_scalar
  rw [h,List.map_id]

theorem zip_table (p xs ts : Point) (start : Nat)
    (hl : xs.length ≤ ts.length)
    (h : ∀ i, ∀ hi : i < ts.length, ts[i] = atIndex p (start+i)) :
    List.zipWith mul ts xs =
      (xs.zipIdx start).map (fun (x,i) => mul x (atIndex p i)) := by
  induction xs generalizing ts start with
  | nil => simp
  | cons x xs ih =>
    cases ts with
    | nil => simp at hl
    | cons t ts =>
      rw [List.zipIdx_cons,List.zipWith_cons_cons,List.map_cons]
      have ht := h 0 (by simp)
      simp only [List.getElem_cons_zero,Nat.add_zero] at ht
      rw [ht,mul_comm_raw _ x,ih ts (start+1) (by simpa using hl)]
      intro i hi
      have hd := h (i+1) (by simpa using hi)
      rw [List.getElem_cons_succ] at hd
      rw [show start+1+i=start+(i+1) by omega]
      exact hd

theorem dot_table (p xs : Point) (h : xs.length ≤ 2^p.length) :
    dot (table p) xs = mle xs p := by
  rw [dot,zip_table p xs (table p) 0 (by rwa [table_length]) (by
    intro i hi
    rw [Nat.zero_add]
    exact table_entry p i hi)]
  rfl

end
end FlatLink
