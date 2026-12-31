module
public import DigestWindow.Forest
@[expose] public section
namespace DigestWindow
open Aeneas Aeneas.Std Result ScalarBridge RustEval FlatProtocol FlatSpec
open Compact.Portable RustPilot
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 500000

def words (n : Nat) (bs : Bytes) :=
  List.ofFn fun i : Fin n => low 8 (bs.drop (8*i.val))

def putOne (i j : Nat) (ws : List Nat) (a : Nat) (_ : PUnit) :
    NativePlan.Flow (ForInStep PUnit) := do
  NativePlan.fixWord i (j+a) (ws[a]?.getD 0)
  return .yield PUnit.unit

def fill (i j : Nat) (ws : List Nat) : NativePlan.Flow Unit := do
  forIn (List.range' 0 ws.length) PUnit.unit (putOne i j ws)

theorem putOne_eq (i j n : Nat) (bs : Bytes) (a : Nat) (h : a < n) :
    putOne i j (words n bs) a = NativePlan.pattern i j bs a := by
  funext z
  simp [putOne,words,h,NativePlan.pattern]

theorem fill_eq (i j n : Nat) (bs : Bytes) :
    fill i j (words n bs) = NativePlan.fixes i j n bs := by
  have len : (words n bs).length = n := by simp [words]
  have aux (t m : Nat) (h : t+m ≤ n) (s : PUnit) :
      forIn (List.range' t m) s (putOne i j (words n bs)) =
        forIn (List.range' t m) s (NativePlan.pattern i j bs) := by
    induction m generalizing t s with
    | zero => simp
    | succ m ih =>
      rw [List.range'_succ,List.forIn_cons,List.forIn_cons,putOne_eq i j n bs t (by omega)]
      congr 1
      funext v;cases v
      · rfl
      · exact ih _ (by omega) _
  simp only [fill,NativePlan.fixes,len,aux 0 n (by omega)]

def key (p : RustPaths.Path) : Key :=
  Std.Array.from (p.pk.val.take 4) (by rw [List.length_take,p.pk.property]; rfl)

theorem key_eq (p : RustPaths.Path) (h : WordDigits.Valid p) :
    key p = NativePlan.keyOf (WordDigits.recovered p).1 := by
  have pk : PathWords.limbs p.pk = PathWords.keyWords (WordDigits.recovered p).1 :=
    congrArg PathReader.Path.key h
  have eq : PathWords.limbs (key p) =
      PathWords.limbs (NativePlan.keyOf (WordDigits.recovered p).1) := by
    rw [WordDigits.key_words,key,PathWords.limbs,Std.Array.from_val,List.map_take]
    rw [PathWords.limbs] at pk
    rw [pk];rfl
  rw [Std.Array.eq_iff]
  exact List.map_injective_iff.mpr (fun _ _ hv => UScalar.eq_of_val_eq hv) eq

theorem pk_eq (p : RustPaths.Path) (h : WordDigits.Valid p) :
    PathWords.limbs p.pk = words 6 (WordDigits.recovered p).1 := by
  have pk : PathWords.limbs p.pk = PathWords.keyWords (WordDigits.recovered p).1 :=
    congrArg PathReader.Path.key h
  rw [pk,words]
  simp only [List.ofFn_succ,List.ofFn_zero]
  rfl

theorem last_eq (p : RustPaths.Path) (h : WordDigits.Valid p) :
    (PathWords.limbs p.pk).drop 4 = words 2 ((WordDigits.recovered p).1.drop 32) := by
  rw [pk_eq p h,words,words]
  simp only [List.ofFn_succ,List.ofFn_zero,List.drop_drop]
  rfl

theorem digest_eq (p : RustPaths.Path) (h : WordDigits.Valid p) :
    PathWords.limbs p.digest = words 4 (WordDigits.recovered p).2 := by
  have dig : PathWords.limbs p.digest = PathWords.digestWords (WordDigits.recovered p).2 :=
    congrArg PathReader.Path.digest h
  rw [dig,words]
  simp only [List.ofFn_succ,List.ofFn_zero]
  rfl
end
end DigestWindow
