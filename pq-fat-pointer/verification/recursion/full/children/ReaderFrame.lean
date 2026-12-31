module
public import ReaderSlots
public import FullTranscript

@[expose] public section
namespace RustFullReader
open Aeneas Aeneas.Std Result WP
open RustFullQuorum (found)

theorem flatMap_length {α β : Type} (f : α → List β) (xs : List α) (k : Nat)
    (width : ∀ x, (f x).length = k) :
    (xs.flatMap f).length = k*xs.length := by
  induction xs with
  | nil => simp
  | cons x xs ih => simp [width,ih,Nat.mul_succ,Nat.add_comm]

theorem flatMap_take {α β : Type} (f : α → List β) (xs : List α) (k : Nat)
    (width : ∀ x ∈ xs, (f x).length = k) (n : Nat) :
    (xs.take n).flatMap f = (xs.flatMap f).take (k*n) := by
  induction xs generalizing n with
  | nil => simp
  | cons x xs ih =>
    cases n with
    | zero => simp
    | succ n =>
      have xWidth := width x (by simp)
      have tail := ih (fun y hy => width y (by simp [hy])) n
      have h : k*(n+1) = (f x).length + k*n := by rw [xWidth,Nat.mul_succ,Nat.add_comm]
      simp only [List.take_succ_cons,List.flatMap_cons,h]
      rw [List.take_append,List.take_of_length_le
        (show (f x).length ≤ (f x).length+k*n by omega),Nat.add_sub_cancel_left,← tail]

theorem boundedSlice {α : Type} (xs payload : List α) (start : Nat)
    (stops : start+payload.length ≤ xs.length) :
    xs.setSlice! start payload = xs.take start ++ payload ++ xs.drop (start+payload.length) := by
  simp only [List.setSlice!,min_eq_left (show payload.length ≤ xs.length-start by omega),
    List.take_length]

theorem flatMap_setSlice {α β : Type} (f : α → List β) (xs : List α) (k j start : Nat)
    (payload : List β) (new : α)
    (width : ∀ x, (f x).length = k)
    (inside : j < xs.length) (stop : start + payload.length ≤ k)
    (updated : f new = (f xs[j]).setSlice! start payload) :
    (xs.set j new).flatMap f = (xs.flatMap f).setSlice! (k*j+start) payload := by
  induction xs generalizing j with
  | nil => simp at inside
  | cons x xs ih =>
    cases j with
    | zero =>
      simp only [List.set_cons_zero,List.flatMap_cons,Nat.mul_zero,Nat.zero_add]
      rw [updated]
      change (f x).setSlice! start payload ++ xs.flatMap f =
        (f x ++ xs.flatMap f).setSlice! start payload
      have fit : start+payload.length ≤ (f x).length := by rw [width]; exact stop
      rw [boundedSlice _ _ _ fit,boundedSlice _ _ _ (by simp only [List.length_append]; omega),
        List.take_append,List.drop_append]
      rw [Nat.sub_eq_zero_of_le (show start ≤ (f x).length by omega),Nat.sub_eq_zero_of_le fit]
      simp [List.append_assoc]
    | succ j =>
      simp only [List.set_cons_succ,List.flatMap_cons]
      have inside' : j < xs.length := by simp at inside; omega
      rw [ih j inside' (by simpa using updated)]
      have h : k*(j+1)+start = (f x).length + (k*j+start) := by
        rw [width,Nat.mul_succ]; omega
      let i := k*j+start
      have shift : k*j.succ+start = (f x).length + i := h
      rw [shift]
      have fit : i + payload.length ≤ (xs.flatMap f).length := by
        rw [flatMap_length _ _ _ width]
        have le := Nat.mul_le_mul_left k (Nat.succ_le_of_lt inside')
        rw [Nat.mul_succ] at le
        dsimp only [i]
        omega
      rw [boundedSlice _ _ _ fit,boundedSlice _ _ _ (by simp only [List.length_append]; omega),
        List.take_append,List.drop_append]
      rw [List.take_of_length_le (show (f x).length ≤ (f x).length+i by omega),
        Nat.add_sub_cancel_left]
      rw [show (f x).length + i + payload.length = (f x).length + (i+payload.length) by omega,
        Nat.add_sub_cancel_left]
      rw [List.drop_of_length_le (show (f x).length ≤ (f x).length+(i+payload.length) by omega)]
      simp [List.append_assoc]


def flatBlocks (b : Blocks) : List U64 := b.val.flatMap (·.val)

theorem setSlot_flat (b : Blocks) (j start stop : Usize) (slot : Slot) (out : Blocks)
    (index : j.val < 3) (width : stop.val = start.val + 4) (ends : stop.val ≤ 8)
    (write : setSlot b j start stop slot = ok out) :
    flatBlocks out = (flatBlocks b).setSlice! (8*j.val+start.val) slot.val := by
  obtain ⟨r,new,run,shape,part⟩ := setSlot_exact b j start stop slot index width ends
  have equal : r = out := Result.ok_injective (run.symm.trans write)
  subst out
  rw [flatBlocks,shape,Array.set_val_eq]
  have inside : j.val < b.val.length := by
    rw [show b.val.length = 3 from b.property]
    exact index
  exact flatMap_setSlice (fun v : Block => v.val) b.val 8 j.val start.val slot.val new
    (fun x => x.property) inside (by rw [show slot.val.length = 4 from slot.property]; omega) part

def frameWords (cv : Slot) (pending : List Slot) : List U64 :=
  cv.val ++ pending.flatMap (·.val) ++ List.replicate (24-4*(pending.length+1)) 0#u64

theorem frameWords_append (cv : Slot) (pending : List Slot) (x : Slot) (count : pending.length < 4) :
    (frameWords cv pending).setSlice! (4*(pending.length+1)) x.val = frameWords cv (pending ++ [x]) := by
  let before := cv.val ++ pending.flatMap (·.val)
  have len : before.length = 4*(pending.length+1) := by
    change (cv.val ++ pending.flatMap (·.val)).length = _
    rw [List.length_append,flatMap_length (fun a : Slot => a.val) pending 4 (fun a => a.property)]
    rw [show cv.val.length = 4 from cv.property]
    omega
  have width : x.val.length = 4 := x.property
  let spare := 24-4*(pending.length+1)
  have fit : before.length + x.val.length ≤ (before ++ List.replicate spare 0#u64).length := by
    simp only [List.length_append,List.length_replicate,width,len]
    dsimp only [spare]
    omega
  change (before ++ List.replicate spare 0#u64).setSlice! (4*(pending.length+1)) x.val = _
  rw [← len,boundedSlice _ _ _ fit,List.take_left,List.drop_append]
  rw [List.drop_of_length_le (show before.length ≤ before.length+x.val.length by omega),
    List.nil_append,Nat.add_sub_cancel_left,List.drop_replicate,width]
  have remaining : spare-4 = 24-4*((pending ++ [x]).length+1) := by
    simp only [spare,List.length_append,List.length_singleton]
    omega
  rw [remaining]
  simp [frameWords,before,List.append_assoc]

theorem loopFrame (it : Slots) (b : Blocks) (cv : Slot)
    (count : it.count.val = it.iter.i) (width : it.iter.slice.val.length ≤ 4)
    (frame : flatBlocks b = frameWords cv (it.iter.slice.val.take it.iter.i)) :
    ∃ out, Reader.squeeze_loop it b = ok out ∧
      flatBlocks out = frameWords cv it.iter.slice.val := by
  by_cases inside : it.iter.i < it.iter.slice.val.length
  · obtain ⟨next,out,j,start,stop,src,pos,nc,jEq,startEq,endEq,put,loop⟩ :=
      loopStep it b inside count width
    have address : 8*j.val+start.val = 4*(it.iter.i+1) := by
      rw [jEq,startEq,NamedRoster.Recursion.Transcript.offset]
    have nextFrame : flatBlocks out = frameWords cv (next.iter.slice.val.take next.iter.i) := by
      rw [setSlot_flat b j start stop _ out (by omega) endEq (by omega) put,frame,address,src,pos,
        List.take_succ_eq_append_getElem inside]
      have n : (it.iter.slice.val.take it.iter.i).length = it.iter.i := by
        rw [List.length_take,min_eq_left (by omega)]
      conv_lhs => congr; rfl; rw [← n]
      exact frameWords_append cv _ _ (by omega)
    rw [loop]
    exact loopFrame next out cv nc (by rw [src]; exact width) nextFrame |>.imp
      (fun out h => ⟨h.1,by rw [← src]; exact h.2⟩)
  · exact ⟨b,loopDone it b (by omega),by rwa [List.take_of_length_le (by omega)] at frame⟩
termination_by it.iter.slice.val.length - it.iter.i
decreasing_by
  rw [src,pos]
  omega

end RustFullReader
