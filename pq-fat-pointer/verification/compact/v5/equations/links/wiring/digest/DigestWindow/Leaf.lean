module
import all TapeScalar
public import DigestWindow.Window
public import WordDigits.Native
@[expose] public section
namespace DigestWindow
open Aeneas Aeneas.Std Result ScalarBridge RustEval FlatProtocol FlatSpec
open Compact.Portable RustPilot
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 500000

theorem leaf_ok (p : Path) (t : Idx) (ht : t.val < 16) :
    ∃ z, leaf p t = ok z ∧ z.val = packed p >>> (11*t.val) % 2048 := by
  obtain ⟨pos,hp,pv⟩ := RustYmm.of_spec (Usize.mul_spec (x := t) (y := 11#usize) (by scalar_tac))
  obtain ⟨i,hi,iv⟩ := RustYmm.of_spec (Usize.div_spec pos (y := 64#usize) (by decide))
  obtain ⟨r,hr,rv⟩ := RustYmm.of_spec (Usize.rem_spec pos (y := 64#usize) (by decide))
  change pos.val = t.val * 11 at pv
  change i.val = pos.val / 64 at iv
  change r.val = pos.val % 64 at rv
  have small : i.val < 3 := by omega
  obtain ⟨j,hj,jv⟩ := RustYmm.of_spec (Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac))
  obtain ⟨a,b,y,ha,hb,hy,hv⟩ := index p i j small jv
  let w := UScalar.cast .U128 a ||| y
  obtain ⟨v,hs,sv,_⟩ := RustYmm.of_spec (UScalar.ShiftRight_spec w r
    (by change r.val < 128;omega))
  refine ⟨UScalar.cast .U64 (v &&& 2047#u128),?_,?_⟩
  · simp only [leaf,hp,hi,ha,hj,hb,hy,hr,lift,bind_ok]
    unfold w at hs
    rw [hs,bind_ok]
  · have eq := WordDigits.extract w v 2047#u128 r.val 11 (by decide) sv rfl
    have he : 11*t.val = 64*i.val+r.val := by omega
    rw [eq,FatPointer.Wots.slice,show w.val = _ from hv,he,
      slice _ _ _ (by omega)];rfl
end
end DigestWindow
