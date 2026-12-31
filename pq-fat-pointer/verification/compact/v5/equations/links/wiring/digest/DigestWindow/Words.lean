module
import all TapeScalar
public import DigestWindow.Funs
public import WordDigits.Native
@[expose] public section
namespace DigestWindow
open Aeneas Aeneas.Std Result ScalarBridge RustEval FlatProtocol FlatSpec
open Compact.Portable RustPilot
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 500000

def path (p : RustPaths.Path) : Path := ⟨p.digest⟩
def word (p : Path) (i : Nat) (h : i < 4) : Nat :=
  (RustEval.get p.digest ⟨i,h⟩).val
def packed (p : Path) :=
  word p 0 (by decide) + 2^64 * (word p 1 (by decide) +
    2^64 * (word p 2 (by decide) + 2^64 * word p 3 (by decide)))

theorem bound (p : Path) (i : Nat) (h : i < 4) :
    word p i h < 2^64 := (RustEval.get p.digest ⟨i,h⟩).hBounds

theorem limbs (p : Path) :
    PathWords.limbs p.digest =
      [word p 0 (by decide),word p 1 (by decide),word p 2 (by decide),word p 3 (by decide)] := by
  have len : p.digest.val.length = 4 := p.digest.property
  rw [PathWords.limbs]
  apply List.ext_getElem
  · simp [len]
  · intro i hi hi'
    have hb : i < 4 := by simpa using hi'
    have hu : i = 0 ∨ i = 1 ∨ i = 2 ∨ i = 3 := by omega
    rcases hu with rfl|rfl|rfl|rfl <;> simp only [List.getElem_map] <;> rfl

theorem packed_eq (p : RustPaths.Path) (h : WordDigits.Valid p) :
    packed (path p) = low 32 (WordDigits.recovered p).2 := by
  have hm : PathWords.limbs (path p).digest = PathWords.digestWords (WordDigits.recovered p).2 :=
    congrArg PathReader.Path.digest h
  rw [limbs,PathWords.digestWords,List.cons.injEq,List.cons.injEq,List.cons.injEq,
    List.cons.injEq] at hm
  rw [packed,hm.1,hm.2.1,hm.2.2.1,hm.2.2.2.1,
    show 32 = 8+(8+(8+8)) by rfl,TapeScalar.low_split,TapeScalar.low_split,TapeScalar.low_split,
    List.drop_drop,List.drop_drop]
  rfl

theorem shift (p : Path) (i : Nat) (h : i < 3) :
    word p i (by omega) + 2^64*word p (i+1) (by omega) =
      packed p / 2^(64*i) % 2^128 := by
  have a := bound p 0 (by decide)
  have b := bound p 1 (by decide)
  have c := bound p 2 (by decide)
  have d := bound p 3 (by decide)
  rw [packed]
  have hu : i = 0 ∨ i = 1 ∨ i = 2 := by omega
  rcases hu with rfl|rfl|rfl <;> norm_num <;> omega
end
end DigestWindow
