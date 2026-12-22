module
public import RustField.EqTable
public import RustNeon.Bridge
public import RustYmm.Bridge
@[expose] public section
open Aeneas Aeneas.Std Result ScalarBridge
noncomputable section

namespace RustNeon
open field.gf2_64x3

theorem packed_weights (r a b c d : F192) :
    ∃ y0 y1 y2 y3 : F192,
      mul4 (Std.Array.make 4#usize [r,r,r,r]) (Std.Array.make 4#usize [a,b,c,d]) =
        ok (Std.Array.make 4#usize [y0,y1,y2,y3]) ∧
      [plus (toE a) (toE y0),plus (toE b) (toE y1),plus (toE c) (toE y2),plus (toE d) (toE y3),
       toE y0,toE y1,toE y2,toE y3] = doubleWeights (toE r) [toE a,toE b,toE c,toE d] := by
  have h (x : F192) : toE (result r x) = times (toE r) (toE x) := by
    apply scalar_inj
    rw [result_eq,times_scalar]
  refine ⟨_,_,_,_,mul4_correct r r r r a b c d, ?_⟩
  rw [h,h,h,h]
  rfl
end RustNeon

namespace RustYmm
open field.gf2_64x3

theorem packed_weights (r a b c d : F192) :
    ∃ y0 y1 y2 y3 : F192,
      mul4 (Std.Array.make 4#usize [r,r,r,r]) (Std.Array.make 4#usize [a,b,c,d]) =
        ok (Std.Array.make 4#usize [y0,y1,y2,y3]) ∧
      [plus (toE a) (toE y0),plus (toE b) (toE y1),plus (toE c) (toE y2),plus (toE d) (toE y3),
       toE y0,toE y1,toE y2,toE y3] = doubleWeights (toE r) [toE a,toE b,toE c,toE d] := by
  have h (x : F192) : toE (result r x) = times (toE r) (toE x) := by
    apply scalar_inj
    rw [result_eq,times_scalar]
  refine ⟨_,_,_,_,mul4_correct r r r r a b c d, ?_⟩
  rw [h,h,h,h]
  rfl
end RustYmm
end
