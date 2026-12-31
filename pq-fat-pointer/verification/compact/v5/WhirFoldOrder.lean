module
import all ReaderNonceMix
public import WhirFoldLanes
public import WhirBatch

/-! Exact decoded lanes, including left padding of the first leaf and
    little-endian regrouping of extension words. -/
@[expose] public section
namespace Compact.Portable.WhirFold
open Aeneas Aeneas.Std Result WP alloc.vec ScalarBridge
open FlatSpec FlatProtocol FlatProtocol.Algebra MerkleFrontier WhirBatch
set_option maxHeartbeats 1500000
set_option maxRecDepth 1900

private theorem join (x y : Nat) (bound : x < 2^64) :
    (x ^^^ (y <<< 64)) = x + 2^64*y := by
  have eq := ReaderNonce.xor_pair x 0 0 y bound (by decide)
  rw [Nat.shiftLeft_eq,Nat.mul_comm]
  simpa using eq

theorem pack (a b c : U64) :
    scalar ⟨a,b,c⟩ = TapeScalar.pack (a.val,b.val,c.val) := by
  have low : a.val < 2^64 := a.bv.isLt
  have mid : b.val < 2^64 := b.bv.isLt
  have hi : c.val <<< 128 = (c.val <<< 64) <<< 64 := by rw [←Nat.shiftLeft_add]
  simp only [scalar,TapeScalar.pack]
  rw [Nat.xor_assoc,hi,←Nat.shiftLeft_xor_distrib,join _ _ low,join _ _ mid]
  rw [Nat.mul_add,←Nat.mul_assoc,←Nat.add_assoc]
  rfl

private theorem unpack_list (n : Nat) (p : Bytes) :
    unpack n p = (List.range n).map (fun i => low 8 (p.drop (8*i))) := by
  induction n generalizing p with
  | zero => rfl
  | succ n ih =>
    rw [unpack,ih,List.range_succ_eq_map,List.map_cons,List.map_map]
    simp only [Nat.mul_zero,List.drop_zero,Function.comp_def,List.drop_drop,Nat.mul_succ]
    simp only [Nat.add_comm 8]

theorem reversed (words : List U64) :
    (packed true words).map scalar = (words.map (·.val)).reverse := by
  apply List.ext_getElem?
  intro i
  by_cases hi : i < words.length
  · have valid : words.length - 1 - i < words.length := by omega
    rw [List.getElem?_reverse (by simpa using hi)]
    simp only [packed,count,ite_true,List.getElem?_map,List.getElem?_range hi,List.length_map,
      Option.map_some,lane,word,List.getElem?_eq_getElem valid,Option.getD_some,pack]
    simp [TapeScalar.pack]
  · have size : (packed true words).length ≤ i := by simp [packed,count]; omega
    rw [List.getElem?_eq_none (by rw [List.length_map]; exact size),
      List.getElem?_eq_none (by rw [List.length_reverse,List.length_map]; omega)]

private theorem triple_values (words : List U64) (p : Bytes) (n : Nat)
    (values : words.map (·.val) = unpack n p)
    (i : Nat) (bound : 3*i+2 < n) :
    scalar (lane false words i) = low 24 (p.drop (24*i)) := by
  have get (j : Nat) (h : j < n) : (word words j).val = low 8 (p.drop (8*j)) := by
    have atIndex := congrArg (fun l : List Nat => l[j]?) values
    simp only [unpack_list,List.getElem?_map,List.getElem?_range h,Option.map_some] at atIndex
    obtain ⟨u,here,hu⟩ := Option.map_eq_some_iff.mp atIndex
    rw [word,here,Option.getD_some,hu]
  rw [←TapeScalar.packed]
  simp only [lane,Bool.false_eq_true,ite_false,pack,TapeScalar.limbs,List.drop_drop]
  rw [get _ (by omega),get _ (by omega),get _ (by omega)]
  rw [show 8*(3*i) = 24*i by omega,show 8*(3*i+1) = 24*i+8 by omega,
    show 8*(3*i+2) = 24*i+16 by omega]

theorem triples (words : List U64) (p : Bytes) (values : words.map (·.val) = unpack 48 p) :
    (packed false words).map scalar = (List.range 16).map (fun i => low 24 (p.drop (24*i))) := by
  have len := congrArg List.length values
  rw [unpack_list,List.length_map,List.length_map,List.length_range] at len
  have size : count false words = 16 := by simp [count,len]
  rw [packed,size,List.map_map]
  apply List.map_congr_left
  intro i hi
  exact triple_values words p 48 values i (by rw [List.mem_range] at hi; omega)

theorem ordered (v : FlatProtocol.Level) (words : Vec U64) (p : Bytes) (cell : Cell v words p)
    (valid : (v.folds = 6 ∧ v.final = false ∧ v.words ≤ 64) ∨
      (v.folds = 4 ∧ v.words = 48)) :
    (packed (v.folds == 6) words.val).length = 2^v.folds ∧
    (packed (v.folds == 6) words.val).map scalar = Algebra.lanes v p := by
  have raw := cell.2
  have len := congrArg List.length raw
  rw [leafWords,unpack_list,List.length_map,List.length_append,List.length_replicate,
    List.length_map,List.length_range] at len
  rcases valid with ⟨first,last,cap⟩ | ⟨later,countEq⟩
  · have w : ReadStore.width v = 64 := by simp [ReadStore.width,first,last]
    rw [w] at len
    have countEq : words.val.length = 64 := by omega
    constructor
    · simp [packed,count,first,countEq]
    · rw [first,beq_self_eq_true,reversed,raw,leafWords,w,List.reverse_append,unpack_list,
        List.reverse_replicate]
      simp only [Algebra.lanes,first,beq_self_eq_true,ite_true]
  · have w : ReadStore.width v = 48 := by simp [ReadStore.width,later,countEq]
    rw [w,countEq] at len
    have count : words.val.length = 48 := by omega
    constructor
    · simp [packed,WhirFold.count,later,count]
    · have h : words.val.map (·.val) = unpack 48 p := by simpa [leafWords,w,countEq] using raw
      simpa [Algebra.lanes,later] using triples words.val p h

end Compact.Portable.WhirFold
