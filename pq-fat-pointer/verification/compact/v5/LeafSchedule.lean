module
public import Std

/-! A request for fixed-width suffixes consumes complete rows only.
    Model the actual unread prefix even when the next row is short. -/
@[expose] public section
namespace Compact.Portable.LeafSchedule

def consumed (n stride count : Nat) : Nat := min count (n / stride) * stride

theorem limit (n stride count : Nat) : consumed n stride count ≤ n := by
  unfold consumed
  rw [Nat.mul_comm]
  exact Nat.le_trans (Nat.mul_le_mul_left _ (Nat.min_le_right _ _)) (Nat.mul_div_le n stride)

theorem short (n stride count : Nat) (small : n < stride) : consumed n stride count = 0 := by
  simp [consumed,Nat.div_eq_of_lt small]

theorem advance (n stride count : Nat) (fits : stride ≤ n) :
    consumed n stride (count+1) = stride + consumed (n-stride) stride count := by
  by_cases zero : stride = 0
  · simp [zero,consumed]
  · unfold consumed
    rw [Nat.div_eq_sub_div (by omega) fits,Nat.add_min_add_right,Nat.succ_mul,Nat.add_comm]

theorem complete (n stride count : Nat) (fits : count * stride ≤ n) :
    consumed n stride count = count * stride := by
  by_cases zero : stride = 0
  · simp [zero,consumed]
  · have enough := (Nat.le_div_iff_mul_le (by omega : 0 < stride)).mpr fits
    rw [consumed,Nat.min_eq_left enough]

theorem truncated (n stride count : Nat) (shortage : n < count * stride) :
    n - consumed n stride count = n % stride := by
  have positive : 0 < stride := by
    apply Nat.pos_of_ne_zero
    intro zero
    simp [zero] at shortage
  have small : n / stride < count := by
    apply Nat.lt_of_not_ge
    intro enough
    exact Nat.not_le_of_gt shortage ((Nat.le_div_iff_mul_le positive).mp enough)
  rw [consumed,Nat.min_eq_right (Nat.le_of_lt small),Nat.mul_comm,Nat.mod_eq_sub_mul_div]

end Compact.Portable.LeafSchedule
