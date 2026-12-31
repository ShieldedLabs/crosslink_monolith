module
import all TapeBufferReader
public import WhirDispatch
public import ReadCapture

/-! Every subtraction, shift, and addition in both branches of the
    translated checked driver is in range on the v5 schedule. -/
@[expose] public section
namespace Compact.Portable.WhirDimensions
open Aeneas Aeneas.Std Result WP FlatProtocol FlatProtocol.Algebra
open WhirDispatch RustChecked
set_option maxHeartbeats 1200000

def before (i : Nat) := if i = 0 then 0 else 2 + 4*i

structure ShapeAt (g : Shape) (mu lanes : Usize) : Prop where
  range : 18 ≤ g.mu ∧ g.mu ≤ 30
  width : 1 ≤ g.lanes ∧ g.lanes ≤ 64
  size : mu.val = g.mu
  columns : lanes.val = g.lanes

structure Step (mu lanes f rate start : Usize) (v : FlatProtocol.Level)
    (left depth words padded : Usize) : Prop where
  remove : mu - start = ok left
  remain : left.val = v.remaining
  add : left + rate = ok depth
  depth_eq : depth.val = v.depth
  sizes : checked.widths (v.folds == 6) lanes f = ok (words,padded)
  row : words.val = v.words
  leaf : padded.val = ReadStore.width v
  final : v.final = true → ∃ n, 1#usize <<< left = ok n ∧ n.val = 2^v.remaining

private theorem extend_shift : (3#usize <<< 4#usize) ⦃ n => n.val = 48 ⦄ := by
  have small : (4#usize).val < System.Platform.numBits := by cases System.Platform.numBits_eq <;> scalar_tac
  apply spec_mono (Usize.ShiftLeft_spec 3#usize 4#usize small)
  intro z hz
  rw [hz.1]
  change 48 % Usize.size = 48
  exact Nat.mod_eq_of_lt (by scalar_tac)

variable {g : Shape} {mu lanes : Usize} {i : Nat} {v : FlatProtocol.Level}

theorem dimensions (valid : ShapeAt g mu lanes) (atLevel : (levels g)[i]? = some v) :
    Fits v ∧ before i + v.folds = before (i+1) ∧ before (i+1) + v.remaining = g.mu := by
  have bound := ReaderLevel.level_bounds g i v valid.range valid.width atLevel
  obtain ⟨hf,hr,_⟩ := profile g i v atLevel
  have grade := (ReaderLevel.query_bounds _ valid.range).1
  have index := (List.getElem?_eq_some_iff.mp atLevel).choose
  simp [levels] at index
  have max : 226 ≤ Usize.max := by scalar_tac
  unfold Fits fitsWord before
  rw [hf]
  split <;> simp only [Nat.succ_ne_zero,ite_false] <;> omega

theorem step (valid : ShapeAt g mu lanes) (atLevel : (levels g)[i]? = some v)
    (h : Fits v) (start : Usize) (len : start.val = before (i+1)) :
    ∃ n d w p, Step mu lanes (machine v.folds h.1)
      (machine (v.depth-v.remaining) h.2.1) start v n d w p := by
  have b := ReaderLevel.level_bounds g i v valid.range valid.width atLevel
  have total := (dimensions valid atLevel).2.2
  have hm := valid.size
  obtain ⟨f,_,depth,words,last⟩ := profile g i v atLevel
  obtain ⟨n,sub,he,_⟩ := TapeBufferReader.found
    (Usize.sub_spec (x := mu) (y := start) (by omega))
  have hy : n.val = v.remaining := by omega
  let rate := machine (v.depth-v.remaining) h.2.1
  have rateEq : rate.val = v.depth-v.remaining := rfl
  have max : 25 ≤ Usize.max := by scalar_tac
  obtain ⟨d,add,hd⟩ := TapeBufferReader.found
    (Usize.add_spec (x := n) (y := rate) (by omega))
  have hd' : d.val = v.depth := by omega
  have final : v.final = true → ∃ z, 1#usize <<< n = ok z ∧ z.val = 2^v.remaining := by
    intro flag
    exact TapeBufferReader.found ((b.2.2.2.2.2.2 flag).2 n hy)
  by_cases first : i = 0
  · subst i
    have initial : v.folds = 6 := f
    have value : machine v.folds h.1 = 6#usize := UScalar.eq_of_val_eq initial
    have long := (ReaderLevel.query_bounds _ valid.range).1
    have range := valid.range
    have more : v.final = false := by
      rw [last]
      simp [Ne.symm (show (queries g.mu).length ≠ 1 by omega)]
    obtain ⟨size,shift,number⟩ := TapeBufferReader.found (ReaderGeometry.shift 6#usize (by decide))
    refine ⟨n,d,lanes,size,sub,hy,add,hd',?_,valid.columns.trans words.symm,?_,final⟩
    · rw [value]
      simp only [checked.widths,initial,beq_self_eq_true,ite_true,shift,bind_ok]
    · simp only [ReadStore.width,more,initial,Bool.not_false,beq_self_eq_true,Bool.and_true,ite_true]
      exact number
  · have later : v.folds = 4 := by simpa [first] using f
    have value : machine v.folds h.1 = 4#usize := UScalar.eq_of_val_eq later
    obtain ⟨size,shift,number⟩ := TapeBufferReader.found extend_shift
    have row : size.val = v.words := by simp [number,words,first]
    refine ⟨n,d,size,size,sub,hy,add,hd',?_,row,?_,final⟩
    · rw [value]
      simp [checked.widths,later,shift]
    · simp [ReadStore.width,later,row]

end Compact.Portable.WhirDimensions
