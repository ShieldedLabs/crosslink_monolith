module
import all TapeScalar
public import WordDigits.Digits
public import NativeInstance
@[expose] public section
namespace WordDigits
open Aeneas Aeneas.Std Result ScalarBridge RustEval FlatProtocol FlatSpec
open Compact.Portable RustPilot
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 400000

theorem wide (a : U64) : (core.convert.num.FromU128U64.from a).val = a.val := by
  change (a.bv.setWidth 128).toNat = _
  rw [BitVec.toNat_setWidth,UScalar.bv_toNat,Nat.mod_eq_of_lt (by scalar_tac)]

theorem pair_ok (a b : U64) :
    pair a b = ok (NativePlan.unrank (a.val + 2^64*b.val)) := by
  obtain ⟨hi,hhi,hv,_⟩ := RustYmm.of_spec
    (U128.ShiftLeft_IScalar_spec (core.convert.num.FromU128U64.from b) 64#i32
      (by scalar_tac) (by scalar_tac))
  have hb : b.val < 2^64 := b.hBounds
  have value : (core.convert.num.FromU128U64.from a ||| hi).val = a.val + 2^64*b.val := by
    rw [UScalar.val_or,wide,hv,wide,Nat.shiftLeft_eq]
    change a.val ||| (b.val * 2^64 % U128.size) = _
    rw [U128.size,U128.numBits,UScalarTy.U128_numBits_eq,Nat.mod_eq_of_lt (by omega),
      Nat.mul_comm b.val,Nat.or_comm,PathStep.high_low _ _ 64 (dvd_mul_right _ _) a.hBounds,
      Nat.add_comm]
  simp only [pair,lift,bind_ok,hhi,native_unrank,value]

abbrev Message := Vec 2#usize U64
def firstWord (p : Message) := RustEval.get p ⟨0,by decide⟩
def lastWord (p : Message) := RustEval.get p ⟨1,by decide⟩

theorem words (p : Message) :
    PathWords.limbs p = [(firstWord p).val,(lastWord p).val] := by
  have len : p.val.length = 2 := p.property
  rw [PathWords.limbs]
  apply List.ext_getElem
  · simp [len]
  · intro i hi hi'
    have hb : i < 2 := by simpa using hi'
    have hu : i = 0 ∨ i = 1 := by omega
    rcases hu with rfl|rfl <;> simp only [List.getElem_map] <;> rfl

def message (p : RustPaths.Path) (l : Fin 3) := RustEval.get p.messages l

theorem message_word (p : RustPaths.Path) (pk hs : Bytes)
    (he : PathVector.project p = PathReader.decode pk hs) (l : Fin 3) :
    PathWords.limbs (message p l) =
      [low 8 (hs.drop (32+16*l.val)),low 8 (hs.drop (32+16*l.val+8))] := by
  have hm : p.messages.val.map PathWords.limbs = PathWords.messageWords hs :=
    congrArg PathReader.Path.messages he
  have idx := congrArg (fun xs => xs[l.val]?) hm
  change (p.messages.val.map PathWords.limbs)[l.val]? = (PathWords.messageWords hs)[l.val]? at idx
  have bound : l.val < p.messages.val.length := by rw [p.messages.property];exact l.isLt
  rw [List.getElem?_map,List.getElem?_eq_getElem bound,Option.map_some] at idx
  have v : (PathWords.messageWords hs)[l.val]? = some
      [low 8 (hs.drop (32+16*l.val)),low 8 (hs.drop (32+16*l.val+8))] := by
    fin_cases l <;> rfl
  exact Option.some.inj (idx.trans v)

theorem message_pair (p : RustPaths.Path) (pk hs : Bytes)
    (he : PathVector.project p = PathReader.decode pk hs) (l : Fin 3) :
    pair (firstWord (message p l)) (lastWord (message p l)) =
      ok (NativePlan.unrank (low 16 (ChainStep.hint hs l.val))) := by
  have hx := message_word p pk hs he l
  rw [words,List.cons.injEq,List.cons.injEq] at hx
  rw [pair_ok,hx.1,hx.2.1]
  have low16 : low 16 (ChainStep.hint hs l.val) = low 16 (hs.drop (32+16*l.val)) := by
    simp [low,ChainStep.hint,List.take_take]
  rw [low16,show 16 = 8+8 by rfl,TapeScalar.low_split,List.drop_drop];rfl
end
end WordDigits
