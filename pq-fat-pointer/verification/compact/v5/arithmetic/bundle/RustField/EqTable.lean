module
public import RustField.Unit
@[expose] public section
namespace ScalarBridge
open FlatProtocol
noncomputable section

/-- One iteration of fill_eq_doubling, in the mul4 operand order. -/
def doubleWeights (r : E) (ws : List E) :=
  ws.map (fun x => plus x (times r x)) ++ ws.map (times r)

/-- The scalar tail calls multiplication with opposite operands. -/
theorem double_tail (r : E) (ws : List E) :
    doubleWeights r ws =
      ws.map (fun x => plus x (times x r)) ++ ws.map (fun x => times x r) := by
  unfold doubleWeights
  rw [show times r = fun x => times x r by funext x; exact times_comm r x]

def weights (rs : List E) := rs.foldl (fun ws r => doubleWeights r ws) [one]

theorem weights_snoc (rs : List E) (r : E) :
    weights (rs ++ [r]) = doubleWeights r (weights rs) := by
  rw [weights, List.foldl_append, List.foldl_cons, List.foldl_nil]
  rfl

theorem weights_length (rs : List E) : (weights rs).length = 2^rs.length := by
  induction rs using List.reverseRecOn with
  | nil => rfl
  | append_singleton rs r ih =>
    simp only [weights_snoc, doubleWeights, List.length_append, List.length_map, ih,
      List.length_cons, List.length_nil, pow_succ]
    omega

def bitsWords (n i : Nat) := (List.range n).map fun j => if i.testBit j then one else zero

theorem bits_map (n i : Nat) : (bitsWords n i).map scalar = Algebra.bits n i := by
  simp only [bitsWords, List.map_map, Algebra.bits]
  apply List.map_congr_left
  intro j _
  simp only [Function.comp_apply]
  split <;> simp only [one_scalar, zero_scalar]

theorem bits_truncate (n i : Nat) : bitsWords n (i % 2^n) = bitsWords n i := by
  unfold bitsWords
  apply List.map_congr_left
  intro j hj
  simp [Nat.testBit_mod_two_pow, List.mem_range.mp hj]

theorem bits_snoc (n i : Nat) :
    bitsWords (n+1) i = bitsWords n i ++ [if i.testBit n then one else zero] := by
  simp only [bitsWords,List.range_succ,List.map_append,List.map_cons,List.map_nil]

theorem eq_snoc (rs : List E) (r : E) (i : Nat) :
    eqWords (rs ++ [r]) (bitsWords (rs.length+1) i) =
    if i.testBit rs.length then times r (eqWords rs (bitsWords rs.length i))
    else plus (eqWords rs (bitsWords rs.length i)) (times r (eqWords rs (bitsWords rs.length i))) := by
  have hlen : rs.length = (bitsWords rs.length i).length := by simp [bitsWords]
  rw [bits_snoc]
  simp only [eqWords, List.zipWith_append hlen, List.foldl_append,
    List.zipWith_cons_cons, List.zipWith_nil_right, List.foldl_cons, List.foldl_nil]
  split
  · rw [plus_comm one r, plus_assoc, plus_self, plus_zero, times_comm]
  · rw [plus_zero, times_plus, times_one, times_comm _ r]

theorem weights_get (rs : List E) (i : Nat) (hi : i < (weights rs).length) :
    (weights rs)[i] = eqWords rs (bitsWords rs.length i) := by
  induction rs using List.reverseRecOn generalizing i with
  | nil =>
    have h : i = 0 := by rw [weights_length] at hi; simp at hi; exact hi
    subst i
    rfl
  | append_singleton rs r ih =>
    have hbound := hi
    simp only [weights_length, List.length_append, List.length_cons, List.length_nil, pow_succ] at hbound
    simp only [weights_snoc, doubleWeights, List.length_append, List.length_cons,
      List.length_nil, eq_snoc] at hi ⊢
    by_cases low : i < 2^rs.length
    · rw [List.getElem_append_left (by simpa [weights_length] using low), List.getElem_map, ih,
        Nat.testBit_lt_two_pow low]
      rfl
    · have top : i - 2^rs.length < 2^rs.length := by omega
      have bit : i.testBit rs.length = true := by
        have e : 2^rs.length + (i-2^rs.length) = i := by omega
        conv => lhs; lhs; rw [← e]
        rw [Nat.testBit_two_pow_add_eq,Nat.testBit_lt_two_pow top]
        rfl
      have eq : bitsWords rs.length (i-2^rs.length) = bitsWords rs.length i := by
        rw [← bits_truncate rs.length i, Nat.mod_eq_sub_mod (by omega), Nat.mod_eq_of_lt top]
      rw [List.getElem_append_right (by simp [weights_length]; omega), List.getElem_map,
        ih, List.length_map, weights_length, eq, bit]
      rfl

theorem weights_correct (rs : List E) (i : Nat) (hi : i < (weights rs).length) :
    scalar ((weights rs)[i]) = Algebra.eq (rs.map scalar) (Algebra.bits rs.length i) := by
  rw [weights_get, eq_correct, bits_map]
end
end ScalarBridge
