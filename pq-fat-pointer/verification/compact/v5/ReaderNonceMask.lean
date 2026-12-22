module
public import ReaderNonceMix

/-! Checked shift, saturating fallback and low-word test on the generated callback. -/
@[expose] public section
namespace Compact.Portable.ReaderNonce
open Aeneas Aeneas.Std Result WP RustNonce
set_option maxHeartbeats 500000

def mask (bits : U32) : Result U64 := do
  let o ← RustNonce.core.num.U64.checked_shl 1#u64 bits
  RustNonce.core.option.Option.map_or
    transcript.Transcript.grind_check.closure.Insts.CoreOpsFunctionFnOnceTupleU64U64
    o Aeneas.Std.core.num.U64.MAX ()

theorem mask_exact (bits : U32) :
    mask bits ⦃ m => m.val = 2^min bits.val 64 - 1 ⦄ := by
  by_cases h : bits.val < 64
  · have small : 2^bits.val < 2^64 := Nat.pow_lt_pow_right (by decide) h
    let a : U64 := UScalar.ofNatCore (((1#u64).val <<< bits.val) % 2^64)
      (Nat.mod_lt _ (by decide))
    have aeq : a.val = 2^bits.val := by
      rw [show a.val = ((1#u64).val <<< bits.val) % 2^64 from UScalar.ofNatCore_val_eq _,
        show (1#u64).val = 1 by rfl, Nat.shiftLeft_eq, one_mul, Nat.mod_eq_of_lt small]
    have pos : (1#u64).val ≤ a.val := by
      rw [aeq]
      exact Nat.one_le_pow _ _ (by decide)
    simp only [mask, RustNonce.core.num.U64.checked_shl, h, ite_true, bind_ok,
      RustNonce.core.option.Option.map_or]
    apply spec_mono (U64.sub_spec pos)
    intro z eq
    rw [eq.1, aeq, show (1#u64).val = 1 by rfl, min_eq_left h.le]
  · simp only [mask, RustNonce.core.num.U64.checked_shl, h, ite_false, bind_ok,
      RustNonce.core.option.Option.map_or, spec_ok, min_eq_right (by omega : 64 ≤ bits.val)]
    rfl

theorem zero_iff (x : U64) : x = 0#u64 ↔ x.val = 0 := by
  exact ⟨fun h => h ▸ rfl, fun h => UScalar.eq_of_val_eq h⟩

theorem low_bits (pow m : U64) (n : Nat) (h : m.val = 2^n - 1) :
    pow &&& m = 0#u64 ↔ pow.val % 2^n = 0 := by
  rw [zero_iff,UScalar.val_and,h,Nat.and_two_pow_sub_one_eq_mod]

def passes (pow : U64) (bits : U32) := pow.val % 2^min bits.val 64 = 0

theorem passes17 (pow : U64) : passes pow 17#u32 ↔ pow.val % 131072 = 0 := Iff.rfl

theorem passes_full (pow : U64) (bits : U32) (h : 64 ≤ bits.val) :
    passes pow bits ↔ pow = 0#u64 := by
  unfold passes
  rw [min_eq_right h,Nat.mod_eq_of_lt (show pow.val < 2^64 from pow.hBounds),zero_iff]
end Compact.Portable.ReaderNonce
