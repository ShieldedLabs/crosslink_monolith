module
public import RustSignature.Fill
@[expose] public section
namespace RustSignature
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup FlatProtocol FlatSpec
open Compact.Portable RustPilot
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 700000

theorem loop1 (b : State) (d : Key) (digest j : Idx) (m : Nat) (h : j.val + m = 4)
    {A : Type} (k : PUnit → State → Result A) :
    exec (fillRest digest 14 (PathWords.limbs d) j.val m) b k =
      (do let t ← Builder.signature_loop1 eval b.sink d digest j
          k PUnit.unit {b with sink := t}) := by
  induction m generalizing b j with
  | zero =>
    have ge : ¬j < 4#usize := by change ¬j.val < 4;omega
    rw [Builder.signature_loop1,lift,bind_ok,length,ite_eq_right ge,empty,bind_ok]
  | succ m ih =>
    have lt : j < 4#usize := by change j.val < 4;omega
    have jv := NativePlan.idx_eq (j.val+1) (by omega)
    rw [Builder.signature_loop1,lift,bind_ok,length,ite_eq_left lt,
      plus_idx _ _ (by scalar_tac),bind_ok,read _ _ lt,bind_ok,split,Std.bind_assoc]
    congr 1;funext t
    rw [plus_idx _ _ (by scalar_tac),bind_ok]
    have eq : (NativePlan.idx (j.val+(1#usize:Idx).val)).val = j.val+1 := jv
    rw [←eq,ih {b with sink := t} _ (by omega)]

def sliceKey (a : Vec 6#usize U64) : Result Key := do
  let s ← core.array.Array.index (core.ops.index.IndexSlice
      (core.slice.index.SliceIndexRangeToUsizeSlice U64)) a { «end» := 4#usize }
  let r ← core.array.TryFromArrayCopySlice.try_from 4#usize core.marker.CopyU64 s
  core.result.Result.unwrap core.fmt.DebugTryFromSliceError r

theorem sliceKey_eq (p : RustPaths.Path) : sliceKey p.pk = ok (DigestWindow.key p) := by
  have h : (4#usize:Idx).val ≤ (Std.Array.to_slice p.pk).length := by
    change (4#usize:Idx).val ≤ (Std.Array.to_slice p.pk).val.length
    rw [Std.Array.val_to_slice,p.pk.property];decide
  rw [sliceKey,Std.Array.index_SliceIndexRangeToUsizeSlice,
    core.slice.index.SliceIndexRangeToUsizeSlice.index,ite_eq_left h,bind_ok,
    core.array.TryFromArrayCopySlice.try_from,dite_eq_left,bind_ok]
  · simp only [core.result.Result.unwrap,DigestWindow.key,Std.Slice.from_val,
      Std.Array.val_to_slice,List.slice,List.drop_zero,Nat.sub_zero]
    rfl
  · simp [Std.Slice.length,Std.Slice.from_val,Std.Array.val_to_slice,List.slice,p.pk.property]

theorem loop0k (b : State) (p : Path) (msg j : Idx) (m : Nat) (h : j.val + m = 6)
    {A : Type} (k : State → Vec 6#usize U64 → Key → Vec 3#usize (Vec 2#usize U64) → Result A) :
    exec (fillRest msg 4 (PathWords.limbs p.pk) j.val m) b (fun _ t => k t p.pk p.digest p.messages) =
      (do let z ← Builder.signature_loop0 eval b p msg j
          k z.1 z.2.1 z.2.2.1 z.2.2.2) := by
  induction m generalizing b j with
  | zero =>
    have ge : ¬j < 6#usize := by change ¬j.val < 6;omega
    rw [Builder.signature_loop0,lift,bind_ok,length,ite_eq_right ge,empty,bind_ok]
  | succ m ih =>
    have lt : j < 6#usize := by change j.val < 6;omega
    have jv := NativePlan.idx_eq (j.val+1) (by omega)
    rw [Builder.signature_loop0,lift,bind_ok,length,ite_eq_left lt,
      plus_idx _ _ (by scalar_tac),bind_ok,read _ _ lt,bind_ok,split,Std.bind_assoc]
    congr 1;funext t
    rw [plus_idx _ _ (by scalar_tac),bind_ok]
    have eq : (NativePlan.idx (j.val+(1#usize:Idx).val)).val = j.val+1 := jv
    rw [←eq,ih _ _ (by omega)]
end
end RustSignature
