module
public import Points.Controller
public import VerifyTape.Read
@[expose] public section
namespace RustPackPoints
open Aeneas Aeneas.Std Result WP FlatSpec FlatProtocol Compact.Portable
open Compact.Portable.NativeInitial
open RustPackDot (value)
open FlatProtocol.Algebra (Point mle)
noncomputable section
set_option maxHeartbeats 1650000

def output (low : Point) (width : Nat) (xs : Point) :=
  xs.zipIdx.map fun (v,i) => (low ++ Algebra.bits width i,v)

theorem as_output (low : Point) (width : Nat) (xs : List ops.E) :
    expected low width xs 0 = output low width (xs.map wordValue) := by
  have general (n : Nat) :
      expected low width xs n =
        ((xs.map wordValue).zipIdx n).map fun (v,i) => (low ++ Algebra.bits width i,v) := by
    induction xs generalizing n with
    | nil => rfl
    | cons x xs ih =>
      simp only [expected,List.zipIdx_cons,List.map_cons] at ih ⊢
      rw [ih (n+1)]
  exact general 0

theorem run {α : Type} (layout : ops.HashLayout α) (ctx : α)
    (t : ops.Transcript) (p : Slice ops.F192) (target : ops.F192)
    (groups block high : Usize) (raw : Bytes) (last : Cursor)
    (xs : Point) (tail : List Event)
    (ng : layout.groups ctx = ok groups) (nb : layout.block_log ctx = ok block)
    (nh : layout.high_log ctx = ok high) (bounds : Bounds p block high groups)
    (count : xs.length = groups.val)
    (pending : Pending raw last t (xs.map Event.value ++ tail)) :
    spec (verify_points layout t ctx p target) fun (out,after) =>
      Pending raw last after tail ∧
      if mle xs (upper p block.val) == value target then
        ∃ claims, out = .Ok claims ∧ claims.val.map view = output (lower p block.val) high.val xs
      else out = .Err 1#u8 := by
  obtain ⟨ys,u,read,decoded,post⟩ := RustPackTape.readValues groups count pending
  let parsed : alloc.vec.Vec ops.E := ys
  have reader : ops.Transcript.next_scalars t groups = ok (.Ok parsed,u) := read
  have exactValues : parsed.val.map wordValue = xs := decoded
  have amount : parsed.val.length = groups.val := by
    simpa only [List.length_map,count] using congrArg List.length exactValues
  apply spec_mono (controller layout ctx t u p target parsed groups block high ng nb nh bounds reader amount)
  rintro ⟨out,after⟩ ⟨rfl,result⟩
  refine ⟨post,?_⟩
  rw [as_output,exactValues] at result
  exact result

end
end RustPackPoints
