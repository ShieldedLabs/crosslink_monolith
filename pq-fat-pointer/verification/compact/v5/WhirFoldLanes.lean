module
import all TapeBufferReader
public import RustCheckedFold.Funs

/-! The padded base leaf is reversed as individual words. An extension
    leaf reads ordered little-endian three-word groups. -/
@[expose] public section
namespace Compact.Portable.WhirFold
open Aeneas Aeneas.Std Result WP alloc.vec ScalarBridge RustCheckedFold
set_option maxHeartbeats 1500000
set_option maxRecDepth 1900

def word (xs : List U64) (i : Nat) := xs[i]?.getD 0#u64

def lane (first : Bool) (xs : List U64) (i : Nat) : E :=
  if first then ⟨word xs (xs.length-1-i),0#u64,0#u64⟩
  else ⟨word xs (3*i),word xs (3*i+1),word xs (3*i+2)⟩

def count (first : Bool) (xs : List U64) := if first then xs.length else xs.length / 3

def packed (first : Bool) (xs : List U64) :=
  (List.range (count first xs)).map (lane first xs)

private theorem one (words : Slice field.K) (i : Usize) (bound : i.val < words.val.length) :
    words.index_usize i = ok (word words.val i.val) := by
  obtain ⟨k,eq,h⟩ := TapeBufferReader.found (Slice.index_usize_spec words i bound)
  rw [eq,h,word,List.getElem?_eq_getElem bound]
  rfl

private theorem reverse_word (words : Slice field.K) (n i : Usize)
    (len : n.val = words.val.length) (hi : i.val < n.val) :
    (do
      let prev ← n - 1#usize
      let j ← prev - i
      let a ← words.index_usize j
      field.E.new a 0#u64 0#u64) = ok (lane true words.val i.val) := by
  obtain ⟨prev,sub,hp,_⟩ := TapeBufferReader.found
    (Usize.sub_spec (x := n) (y := 1#usize) (by change 1 ≤ n.val; omega))
  change prev.val = n.val - 1 at hp
  obtain ⟨j,next,hj,_⟩ := TapeBufferReader.found
    (Usize.sub_spec (x := prev) (y := i) (by omega))
  have h := one words j (by omega)
  simp only [sub,next,h,bind_ok,hj,hp,len]
  rfl

private theorem triple (words : Slice field.K) (i : Usize) (hi : i.val < words.val.length / 3) :
    (do
      let j ← 3#usize * i
      let a ← words.index_usize j
      let l ← j + 1#usize
      let b ← words.index_usize l
      let u ← j + 2#usize
      let c ← words.index_usize u
      field.E.new a b c) = ok (lane false words.val i.val) := by
  have max := words.property
  obtain ⟨j,times,hj⟩ := TapeBufferReader.found
    (Usize.mul_spec (x := 3#usize) (y := i) (by change 3*i.val ≤ _; omega))
  change j.val = 3*i.val at hj
  obtain ⟨l,next,hl⟩ := TapeBufferReader.found
    (Usize.add_spec (x := j) (y := 1#usize) (by change j.val+1 ≤ _; omega))
  change l.val = j.val+1 at hl
  obtain ⟨u,last,hu⟩ := TapeBufferReader.found
    (Usize.add_spec (x := j) (y := 2#usize) (by change j.val+2 ≤ _; omega))
  change u.val = j.val+2 at hu
  have a := one words j (by omega)
  have b := one words l (by omega)
  have c := one words u (by omega)
  simp only [times,next,last,a,b,c,bind_ok,hl,hu,hj]
  rfl

private theorem build (first : Bool) (words : Slice field.K) (n : Usize)
    (saved : Vec E) (i : Usize) (length : saved.val.length = i.val)
    (target : n.val = count first words.val) :
    checked_fold.lanes_loop first words n saved i ⦃ out =>
      out.val = saved.val ++ ((List.range n.val).drop i.val).map (lane first words.val) ⦄ := by
  rw [checked_fold.lanes_loop]
  split
  · have lt : i.val < n.val := by scalar_tac
    have pos : i.val < (List.range n.val).length := by simpa using lt
    obtain ⟨ys,push,eq⟩ := TapeBufferReader.found
      (Vec.push_spec saved (lane first words.val i.val) (by rw [length]; scalar_tac))
    obtain ⟨j,inc,hj⟩ := TapeBufferReader.found
      (Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac))
    change j.val = i.val + 1 at hj
    have now : ys.val.length = j.val := by simp [eq,hj,length]
    have later := build first words n ys j now target
    rw [List.drop_eq_getElem_cons pos,List.map_cons,List.getElem_range,←hj]
    have solved : checked_fold.lanes_loop first words n ys j ⦃ out =>
        out.val = saved.val ++ lane first words.val i.val ::
          ((List.range n.val).drop j.val).map (lane first words.val) ⦄ := by
      apply spec_mono later
      intro out hx
      rw [hx,eq,List.append_assoc]
      rfl
    cases first with
    | false =>
      have read := triple words i (show i.val < count false words.val by omega)
      simp only [Bool.false_eq_true,ite_false,read,push,inc,bind_ok]
      exact solved
    | true =>
      have read := reverse_word words n i target lt
      simp only [ite_true,read,push,inc,bind_ok]
      exact solved
  · have done : (List.range n.val).length ≤ i.val := by rw [List.length_range]; scalar_tac
    rw [spec_ok,List.drop_eq_nil_of_le done,List.map_nil,List.append_nil]
termination_by n.val - i.val
decreasing_by omega

theorem lanes (first : Bool) (words : Slice field.K) :
    checked_fold.lanes first words ⦃ xs => xs.val = packed first words.val ⦄ := by
  cases first with
  | true =>
    simp only [checked_fold.lanes,ite_true,bind_ok]
    exact build true words words.len _ 0#usize rfl rfl
  | false =>
    obtain ⟨n,div,hn⟩ := TapeBufferReader.found (Usize.div_spec words.len (by decide : (3#usize).val ≠ 0))
    have eq : n.val = count false words.val := hn
    simp only [checked_fold.lanes,Bool.false_eq_true,ite_false,div,bind_ok]
    apply spec_mono (build false words n _ 0#usize rfl eq)
    intro xs hx
    rw [hx,eq]
    rfl

end Compact.Portable.WhirFold
