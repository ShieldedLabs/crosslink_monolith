module
public import RustField.Carryless
public import RustField.Kmul
@[expose] public section
namespace ScalarBridge
open Aeneas Aeneas.Std Result RustField

def xtime (x : BitVec 64) : BitVec 64 :=
  (x <<< 1) ^^^ (if x.getLsbD 63 then 27 else 0)

theorem xtime_nat (x : BitVec 64) : (xtime x).toNat = timesX x.toNat := by
  rw [xtime, BitVec.toNat_xor, BitVec.toNat_shiftLeft, timesX]
  simp only [BitVec.getLsbD]
  split <;> rfl

set_option maxHeartbeats 5000000 in
theorem shift_reduce (x : BitVec 128) (h : x.getLsbD 127 = false) :
    reduceBits (x <<< 1) = xtime (reduceBits x) := by
  apply BitVec.eq_of_getLsbD_eq
  intro i hi
  simp only [reduceBits, xtime, BitVec.getLsbD_xor, BitVec.getLsbD_setWidth,
    BitVec.getLsbD_shiftLeft, BitVec.getLsbD_ushiftRight, h, apply_ite (fun x : BitVec 64 => x.getLsbD i)]
  interval_cases i <;> norm_num <;> grind
end ScalarBridge
