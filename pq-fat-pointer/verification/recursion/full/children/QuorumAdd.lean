module
public import QuorumBorrow

@[expose] public section
namespace RustFullQuorum
open Aeneas Aeneas.Std Result WP
open Compact.Full.Quorum (carryBit sumBit)
set_option maxRecDepth 3000
set_option maxHeartbeats 2000000

theorem bit_parts (n x : Nat) :
    Compact.Full.Quorum.word (parts n x) = x % 2^n := by
  induction n generalizing x with
  | zero => simp [parts,Compact.Full.Quorum.word,Nat.mod_one]
  | succ n ih =>
    have unfoldParts : parts (n+1) x = x.testBit 0 :: parts n (x/2) := by
      simp [parts,List.range_succ_eq_map,List.map_map,Function.comp_def,Nat.testBit_div_two]
    rw [unfoldParts,Compact.Full.Quorum.word,ih,Nat.pow_succ,Nat.mul_comm _ 2,
      Nat.mod_mul]
    cases bit : x.testBit 0
    · have e : x % 2 = 0 := Nat.mod_two_eq_zero_iff_testBit_zero.mpr bit
      simp [Bool.toNat_false,e]
    · have e : x % 2 = 1 := Nat.mod_two_eq_one_iff_testBit_zero.mpr bit
      simp [Bool.toNat_true,e]

private theorem padded_read (b : ops.Builder) (bits : Array ops.W 64#usize) (ws : List Bool)
    (view : bits.val = ws.map Bool.toNat) (i : Usize)
    (index : i.val < (ws ++ List.replicate 10 false).length) :
    (do
      let o ← core.slice.Slice.get (core.slice.index.SliceIndexUsizeSlice ops.W) bits.to_slice i
      let copy ← core.option.OptionShared0T.copied ops.W.Insts.CoreMarkerCopy o
      core.option.Option.unwrap_or_else add.closure.Insts.CoreOpsFunctionFnOnceTupleW copy b) =
      ok ((ws ++ List.replicate 10 false)[i.val]'index).toNat := by
  have call : core.slice.Slice.get (core.slice.index.SliceIndexUsizeSlice ops.W) bits.to_slice i =
      ok (bits.val[i.val]?) := by
    simp [core.slice.Slice.get,Slice.getElem?_Usize_eq,Array.to_slice]
  rw [call,bind_ok]
  simp only [core.option.OptionShared0T.copied,bind_ok]
  by_cases within : i.val < ws.length
  · rw [view,List.getElem?_map,List.getElem?_eq_getElem within,List.getElem_append_left within]
    rfl
  · have late : ws.length ≤ i.val := by omega
    have none : (bits.val[i.val]?) = none := by
      rw [view,List.getElem?_eq_none_iff,List.length_map]
      exact late
    rw [none,List.getElem_append_right late,List.getElem_replicate]
    rfl

private theorem take_update {α : Type} (xs : List α) (i : Nat) (v : α)
    (bound : i < xs.length) : (xs.set i v).take (i+1) = xs.take i ++ [v] := by
  rw [List.take_succ_eq_append_getElem (by simpa using bound),List.getElem_set_self,
    List.take_set_of_le (by omega)]

theorem add_steps (b : ops.Builder) (dst : Array ops.W 74#usize) (bits : Array ops.W 64#usize)
    (xs ws : List Bool) (view : dst.val = xs.map Bool.toNat) (bitView : bits.val = ws.map Bool.toNat)
    (carry : Bool) (i : Usize) :
    ∃ out, add_loop b dst bits carry.toNat i =
      ok (out,(Compact.Full.Quorum.add (xs.drop i.val)
        ((ws ++ List.replicate 10 false).drop i.val) carry).2.toNat) ∧
      out.val = (xs.take i.val ++ (Compact.Full.Quorum.add (xs.drop i.val)
        ((ws ++ List.replicate 10 false).drop i.val) carry).1).map Bool.toNat := by
  have nx : xs.length = 74 := by simpa [view] using dst.property
  have wn : ws.length = 64 := by simpa [bitView] using bits.property
  rw [add_loop]
  have len : (Array.to_slice dst).len = 74#usize := by apply UScalar.eq_of_val_eq; simp
  rw [lift,bind_ok,len]
  dsimp only
  split
  · rename_i active
    have iv : i.val < 74 := active
    have ix : i.val < xs.length := by omega
    have iy : i.val < (ws ++ List.replicate 10 false).length := by simp [wn]; omega
    let x := xs[i.val]'ix
    let y := (ws ++ List.replicate 10 false)[i.val]'iy
    rw [read_bit dst xs view i ix,bind_ok,lift,bind_ok]
    have read := padded_read b bits ws bitView i iy
    simp only [← Aeneas.Std.bind_assoc] at read ⊢
    rw [read]
    simp only [Aeneas.Std.bind_assoc,bind_ok]
    simp only [ops.W.Insts.CoreOpsArithAddWW.add,ops.W.Insts.CoreOpsArithMulWW.mul,
      bind_ok,sum_value]
    obtain ⟨next,write,placed⟩ := found (Array.update_spec dst i (sumBit x y carry).toNat (by simpa using iv))
    have nextView : next.val = (xs.set i.val (sumBit x y carry)).map Bool.toNat := by
      rw [placed,Array.set_val_eq,view,List.map_set]
    rw [write,bind_ok,carry_value]
    obtain ⟨j,plus,hj⟩ := found (Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac))
    rw [plus,bind_ok]
    obtain ⟨out,exec,endView⟩ :=
      add_steps b next bits (xs.set i.val (sumBit x y carry)) ws nextView bitView (carryBit x y carry) j
    have vj : j.val = i.val + 1 := hj
    rw [vj,List.drop_set_of_lt (by omega)] at endView exec
    rw [take_update xs i.val (sumBit x y carry) ix] at endView
    rw [List.drop_eq_getElem_cons ix,List.drop_eq_getElem_cons iy]
    refine ⟨out,?_,?_⟩
    · exact exec
    · simp only [Compact.Full.Quorum.add,List.append_assoc,List.cons_append,List.nil_append] at endView ⊢
      exact endView
  · rename_i done
    have ix : xs.length ≤ i.val := by scalar_tac
    have iy : (ws ++ List.replicate 10 false).length ≤ i.val := by simp [wn]; scalar_tac
    rw [List.drop_eq_nil_of_le ix,List.drop_eq_nil_of_le iy,List.take_of_length_le ix]
    exact ⟨dst,rfl,by simpa [Compact.Full.Quorum.add] using view⟩
termination_by 74-i.val
decreasing_by
  have changeIndex : j.val = i.val + 1 := hj
  omega

theorem add_word (b : ops.Builder) (acc : Array ops.W 74#usize) (xs : List Bool)
    (view : acc.val = xs.map Bool.toNat) (weight : ops.W) (wide : weight < 2^64)
    (capacity : Compact.Full.Quorum.word xs + weight < 2^74) :
    ∃ out ys, add b acc weight = ok out ∧ out.val = ys.map Bool.toNat ∧
      Compact.Full.Quorum.word ys = Compact.Full.Quorum.word xs + weight := by
  have inputLen : xs.length = 74 := by simpa [view] using acc.property
  let bottom := parts 64 weight
  let padded := bottom ++ List.replicate 10 false
  have bsize : bottom.length = 64 := by simp [bottom,parts]
  have psize : padded.length = xs.length := by simp [padded,bsize,inputLen]
  have weightEq : Compact.Full.Quorum.word padded = weight := by
    change Compact.Full.Quorum.word (parts 64 weight ++ List.replicate 10 false) = weight
    rw [Compact.Full.Quorum.pad,bit_parts,Nat.mod_eq_of_lt wide]
  let bits : Array ops.W 64#usize := Array.from (bottom.map Bool.toNat) (by simpa using bsize)
  have make : ops.W.bits 64#usize weight = ok bits := by
    unfold ops.W.bits
    rw [ite_eq_left (show weight < 2^(64#usize).val from wide)]
    rfl
  obtain ⟨out,run,result⟩ := add_steps b acc bits xs bottom view
    (by rw [Array.from_val]) false 0#usize
  change add_loop b acc bits 0 0#usize =
     ok (out,(Compact.Full.Quorum.add xs padded false).2.toNat) at run
  change out.val = (Compact.Full.Quorum.add xs padded false).1.map Bool.toNat at result
  have valid := Compact.Full.Quorum.add_exact xs padded false psize
  rcases eq : Compact.Full.Quorum.add xs padded false with ⟨ys,c⟩
  rw [eq] at run result valid
  have total := valid.2
  simp only [inputLen,weightEq,Bool.toNat_false,Nat.add_zero] at total
  have carryClear : c = false := by
    cases c with
    | false => rfl
    | true =>
      rw [Bool.toNat_true,mul_one] at total
      omega
  subst c
  have computed : Compact.Full.Quorum.word ys = Compact.Full.Quorum.word xs + weight := by
    simpa only [Bool.toNat_false,Nat.mul_zero,Nat.add_zero] using total
  refine ⟨out,ys,?_,result,computed⟩
  rw [add,make,bind_ok,ops.Builder.zero,bind_ok,run]
  simp only [bind_ok,uncurry_apply_pair,ops.W.is_zero,Bool.toNat_false,ite_true]

end RustFullQuorum
