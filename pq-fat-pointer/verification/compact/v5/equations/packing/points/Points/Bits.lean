module
public import Points.Output
@[expose] public section
namespace RustPackPoints
open Aeneas Aeneas.Std WP Result FlatProtocol
noncomputable section

def digit (i j : Nat) : Scalar := if i.testBit j then 1 else 0

theorem bit_loop (width index start : Usize) (point : alloc.vec.Vec ops.E) (n : Nat)
    (size : start.val + n = width.val)
    (bits : width.val < System.Platform.numBits) (room : point.val.length + n ≤ Usize.max) :
    spec (opening_claims_loop0_loop0 width index point start) fun out =>
      out.val.map wordValue = point.val.map wordValue ++ (List.range' start.val n).map (digit index.val) := by
  induction n generalizing point start with
  | zero =>
    have stop : ¬ start < width := by change ¬ start.val < width.val; omega
    rw [opening_claims_loop0_loop0.eq_def, ite_eq_right stop]
    simp [spec_ok]
  | succ n ih =>
    have go : start < width := by change start.val < width.val; omega
    rw [opening_claims_loop0_loop0.eq_def, ite_eq_left go]
    apply spec_bind (Usize.ShiftRight_spec index start (by omega))
    intro shifted hs
    have shift : shifted.val = index.val >>> start.val := hs.1
    simp only [lift, bind_ok]
    let masked := shifted &&& 1#usize
    have mask : masked.val = (index.val >>> start.val) % 2 := by
      change (shifted &&& 1#usize).val = _
      rw [UScalar.val_and, shift]
      change (index.val >>> start.val) &&& 1 = _
      exact Nat.and_one_is_mod _
    let limb := UScalar.cast .U64 masked
    have room64 : masked.val ≤ UScalar.max .U64 := by
      rw [mask, UScalar.max_UScalarTy_U64_eq, U64.max_eq]
      omega
    have hv : limb.val = masked.val := by
      have good : spec (ok limb) (fun v => v.val = masked.val) := UScalar.cast_inBounds_spec .U64 masked room64
      exact (spec_ok limb).mp good
    have word : wordValue (limb, 0#u64, 0#u64) = digit index.val start.val := by
      simp only [wordValue, fromWords, RustPackDot.value, RustWide.toE, ScalarBridge.scalar]
      change limb.val ^^^ 0 ^^^ 0 = _
      rw [Nat.xor_zero, Nat.xor_zero,hv,mask]
      simp only [digit, Nat.testBit_eq_decide_div_mod_eq, Nat.shiftRight_eq_div_pow]
      by_cases b : index.val / 2^start.val % 2 = 1 <;> simp [b] <;> omega
    change spec (Aeneas.Std.bind (ok ((limb,0#u64,0#u64) : ops.E)) _) _
    erw [bind_ok]
    apply spec_bind (alloc.vec.Vec.push_spec point (limb,0#u64,0#u64) (by omega))
    intro extended he
    apply spec_bind (Usize.add_spec (x := start) (y := 1#usize) (by scalar_tac))
    intro next hn
    change next.val = start.val + 1 at hn
    have extendedLength : extended.val.length = point.val.length + 1 := by
      rw [he,List.length_append]
      rfl
    apply spec_mono (ih next extended (by omega) (by rw [extendedLength]; omega))
    intro out hout
    have single : ([(limb,0#u64,0#u64)] : List ops.E).map wordValue =
        [digit index.val start.val] := congrArg (fun x => [x]) word
    simp only [hout,he,hn,List.map_append,single,List.range'_succ,List.map_cons,
      List.append_assoc,List.singleton_append]

end
end RustPackPoints
