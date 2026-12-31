module
public import LinksOuter.Funs
/-! The evaluator is arbitrary here. We establish the exact call it receives,
    including the concrete checked equality table and both challenge batches,
    without assuming that evaluation succeeds. -/
@[expose] public section
namespace RustLinksOuter
open Aeneas Aeneas.Std Result alloc.vec FlatSpec FlatProtocol
open Compact.Portable Compact.Portable.NativeInitial
open RustPackDot (value)
noncomputable section
set_option maxHeartbeats 1450000

abbrev callback [Reader] :=
  verify.closure.Insts.CoreOpsFunctionFnOnceTupleShared3SliceF192ResultPairF192ArrayF19218VerifierError

theorem invoke [r : Reader] (ctx : RustInstance.Instance)
    (rand : Vec ops.F192) (columns : Row) (point : Slice ops.F192) :
    callback.call_once (embed ctx,rand,columns) point =
      r.evaluate ctx.paths.deref rand.deref point columns ctx.key RustEqChecked.eq_table_checked :=
  rfl

theorem try_wrong {n : Usize} {v : Vec ops.F192} (bad : v.val.length ≠ n.val) :
    Array.Insts.CoreConvertTryFromVecVec.try_from alloc.alloc.Global n v = ok (.Err v) := by
  rw [Array.Insts.CoreConvertTryFromVecVec.try_from,dite_eq_right bad]

theorem try_exact {n : Usize} {v : Vec ops.F192} (h : v.val.length = n.val) :
    Array.Insts.CoreConvertTryFromVecVec.try_from alloc.alloc.Global n v =
      ok (.Ok (Std.Array.from v.val h)) := by
  rw [Array.Insts.CoreConvertTryFromVecVec.try_from,dite_eq_left h]

variable {raw : Bytes} {last : Cursor} {t : ops.Transcript} {tail : List Event}

theorem samples {xs : List Nat} {n : Usize} (len : xs.length = n.val)
    (pending : Pending raw last t (xs.map Event.challenge ++ tail)) :
    ∃ v u, ops.samples t n = ok (v,u) ∧ v.val.map value = xs ∧
      v.val.length = n.val ∧ Pending raw last u tail := by
  obtain ⟨ys,u,draw,equal,size,next⟩ := Pending.samples pending len
  let v := RustLinksTape.asVec (RustLinksTape.fromWords ∘ RustLinksTape.fromNative) ys
  refine ⟨v,u,?_,?_,?_,next⟩
  · rw [ops.samples,RustLinksTape.ops.samples,draw,bind_ok]
    rfl
  · simpa only [v,RustLinksTape.asVec,Vec.from_val,List.map_map,Function.comp_def,
      RustLinksTape.word] using equal
  · simpa only [v,RustLinksTape.asVec,Vec.from_val,List.length_map] using size

theorem handoff [Reader] {i : Input} {ctx : RustInstance.Instance}
    (formed : NativeInstance.Matches ctx i) (p c : List Nat)
    (np : p.length = (shape i.s.signers.card).logCalls) (nc : c.length = 18)
    (pending : Pending raw last t (p.map Event.challenge ++ c.map Event.challenge ++ tail)) :
    ∃ (n : Usize) (rand : Vec ops.F192) (columns : Row) (u : ops.Transcript),
      n.val = (shape i.s.signers.card).logCalls ∧
      rand.val.map value = p ∧ columns.val.map value = c ∧
      Pending raw last u tail ∧
      verify t (embed ctx) = RustLinksTape.verify_dot callback u n (embed ctx,rand,columns) := by
  obtain ⟨_,_,n,_,_,_,_,_,log,_,_,_,_,val,_⟩ := NativeExit.Layout.getters_exact formed
  have get : Instance.log (embed ctx) = ok n := log
  rw [List.append_assoc] at pending
  obtain ⟨rand,b,one,sel,_,after⟩ := samples (np.trans val.symm) pending
  obtain ⟨v,u,two,cs,cap,next⟩ := samples (n := 18#usize) nc after
  let columns : Row := Std.Array.from v.val cap
  refine ⟨n,rand,columns,u,val,sel,?_,next,?_⟩
  · simpa only [columns,Std.Array.from_val] using cs
  · simp only [verify,get,bind_ok,one,uncurry_apply_pair,IO,two,try_exact cap,
      core.result.Result.unwrap]
    rfl

end
end RustLinksOuter
