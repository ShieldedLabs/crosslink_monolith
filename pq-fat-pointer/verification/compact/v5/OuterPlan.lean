module
import all TapeBufferReader
public import CompactAgreement
public import RustOuter
public import PhasePlan

/-!
An arbitrary machine slice supplies one word per level. Each index
selects a fresh schedule before exactly one phase. No premise about
the values, ordering or outcomes of either callback is necessary.
-/
@[expose] public section
namespace Compact.Portable.OuterPlan
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP PhasePlan
set_option maxHeartbeats 900000
set_option maxRecDepth 2048

variable {S E R D : Type} (reader : RustOuter.Reader S E R D)

/-- The second coordinate of each row is its original zero-based index.
    The total length is constant even after earlier rows have succeeded. -/
def indexed (mu lanes : Usize) (length : Nat) : List (Nat × Nat) → R → Op S E R
  | [], root => ret root
  | (count,i) :: tail, root =>
    if h : fitsWord i ∧ fitsWord length ∧ fitsWord count then
      let n := machine count h.2.2
      chain (fun s => reader.schedule s mu lanes (machine i h.1) (machine length h.2.1) n)
        fun data => chain (fun s => reader.phase s root data n)
          fun next => indexed mu lanes length tail (next.getD root)
    else fun _ => fail .panic

def rest (counts : Slice Usize) (i : Nat) : List (Nat × Nat) :=
  ((counts.val.drop i).map (fun x => x.val)).zipIdx i

private theorem pack (n : Usize) (h : fitsWord n.val) : machine n.val h = n :=
  UScalar.eq_of_val_eq rfl

theorem cons (mu lanes length i count : Usize) (tail : List (Nat × Nat)) (root : R) :
    indexed reader mu lanes length.val ((count.val,i.val) :: tail) root =
      chain (fun s => reader.schedule s mu lanes i length count)
        fun data => chain (fun s => reader.phase s root data count)
          fun next => indexed reader mu lanes length.val tail (next.getD root) := by
  have fit : fitsWord i.val ∧ fitsWord length.val ∧ fitsWord count.val := by
    unfold fitsWord
    scalar_tac
  simp only [indexed,dite_eq_left fit,pack]

/-- A failed schedule suppresses even the current phase. -/
theorem schedule_error (mu lanes length i count : Usize) (tail : List (Nat × Nat))
    (root : R) (s t : S) (error : E)
    (stop : reader.schedule s mu lanes i length count = ok (.Err error,t)) :
    indexed reader mu lanes length.val ((count.val,i.val)::tail) root s = ok (.Err error,t) := by
  rw [cons]
  exact first_error _ _ _ _ _ stop

/-- The original phase error and its state survive. No later schedule
    or reader call is required to establish the result. -/
theorem phase_error (mu lanes length i count : Usize) (tail : List (Nat × Nat))
    (root : R) (s t u : S) (data : D) (error : E)
    (row : reader.schedule s mu lanes i length count = ok (.Ok data,t))
    (stop : reader.phase t root data count = ok (.Err error,u)) :
    indexed reader mu lanes length.val ((count.val,i.val)::tail) root s = ok (.Err error,u) := by
  rw [cons]
  simp only [chain,row,stop,bind_ok,uncurry_apply_pair]

/-- A successful phase controls only the next root. A missing replacement
    retains the current root whether or not there are further levels. -/
theorem advance (mu lanes length i count : Usize) (tail : List (Nat × Nat))
    (root : R) (s t u : S) (data : D) (next : Option R)
    (row : reader.schedule s mu lanes i length count = ok (.Ok data,t))
    (phase : reader.phase t root data count = ok (.Ok next,u)) :
    indexed reader mu lanes length.val ((count.val,i.val)::tail) root s =
      indexed reader mu lanes length.val tail (next.getD root) u := by
  rw [cons]
  simp only [chain,row,phase,bind_ok,uncurry_apply_pair]

/-- The guard proves both the slice access and the next increment safe.
    A loop resumed at or past the end immediately returns its input root. -/
theorem loop_eq (s : S) (root : R) (mu lanes : Usize) (counts : Slice Usize) (i : Usize) :
    RustOuter.run_loop reader s root mu lanes counts i =
      indexed reader mu lanes counts.len.val (rest counts i.val) root s := by
  rw [RustOuter.run_loop]
  split
  · have pos : i.val < counts.val.length := by scalar_tac
    obtain ⟨count,read,hc⟩ := TapeBufferReader.found (Slice.index_usize_spec counts i pos)
    have fits : i.val + 1 ≤ Usize.max := Nat.le_trans pos counts.property
    obtain ⟨j,increment,step⟩ := TapeBufferReader.found
      (Usize.add_spec (x := i) (y := 1#usize) fits)
    change j.val = i.val + 1 at step
    have row : rest counts i.val = (count.val,i.val) :: rest counts j.val := by
      simp only [rest,List.drop_eq_getElem_cons pos,List.map_cons,List.zipIdx_cons,step,hc]
    rw [row,cons]
    simp only [read,bind_ok,increment,chain]
    apply congrArg (Aeneas.Std.bind (reader.schedule s mu lanes i counts.len count))
    funext answer
    rcases answer with ⟨(_ | _),t⟩
    · rename_i data
      simp only [uncurry_apply_pair]
      apply congrArg (Aeneas.Std.bind (reader.phase t root data count))
      funext result
      rcases result with ⟨(_ | _),u⟩
      · rename_i next
        cases next <;> simp only [uncurry_apply_pair,bind_ok,Option.getD_none,Option.getD_some]
        all_goals exact loop_eq u _ mu lanes counts j
      · rfl
    · rfl
  · have done : counts.val.length ≤ i.val := by scalar_tac
    simp only [rest,List.drop_eq_nil_of_le done,List.map_nil,List.zipIdx_nil,indexed,ret]
termination_by counts.val.length - i.val
decreasing_by all_goals omega

def numbers (counts : Slice Usize) : List Nat := counts.val.map fun x => x.val

/-- Exact final root and state, or the original error and state at
    rejection. This includes empty inputs, repeated counts and None
    followed by further rows. Outer machine effects are unchanged. -/
theorem run_eq (s : S) (root : R) (mu lanes : Usize) (counts : Slice Usize) :
    RustOuter.run reader s root mu lanes counts =
      indexed reader mu lanes (numbers counts).length (numbers counts).zipIdx root s := by
  rw [RustOuter.run,loop_eq]
  simp only [numbers,rest,List.length_map,Slice.len_val,Slice.length,
    show (0#usize).val = 0 by rfl,List.drop_zero]

end Compact.Portable.OuterPlan
