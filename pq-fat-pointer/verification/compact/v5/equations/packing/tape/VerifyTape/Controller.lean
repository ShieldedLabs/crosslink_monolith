module
public import VerifyTape.Output
@[expose] public section
namespace RustPackTape
open Aeneas Aeneas.Std Aeneas.Std.WP Result FlatProtocol
open RustPackDot (value)
noncomputable section

theorem word_value (x : ops.F192) : wordValue (toWords x) = value x := by
  cases x; rfl

theorem sample_dot {α : Type} (layout : ops.HashLayout α)
    (random : alloc.vec.Vec ops.F192) (values : Slice ops.E) :
    spec (verify.closure.Insts.CoreOpsFunctionFnTupleShared1SliceEF192.call layout random values)
      fun out => value out = Algebra.dot (random.val.map value) (values.val.map wordValue) := by
  unfold verify.closure.Insts.CoreOpsFunctionFnTupleShared1SliceEF192.call ops.packed_dot
  have hs : random.deref.val = random.val := by simp [alloc.vec.Vec.deref]
  change spec (RustPackDot.packed_dot
    (verify.closure.closure.Insts.CoreOpsFunctionFnTupleShared0EF192 layout) random.deref values ())
    (fun out => value out = Algebra.dot (random.val.map value) (values.val.map wordValue))
  rw [← hs]
  exact RustPackDot.packed_dot_exact
    (verify.closure.closure.Insts.CoreOpsFunctionFnTupleShared0EF192 layout) fromWords () (fun _ => rfl)
    random.deref values

theorem weight_dot {α : Type} (layout : ops.HashLayout α) (coefficients weights : Slice ops.F192) :
    spec (ops.packed_dot (verify.closure_1.Insts.CoreOpsFunctionFnTupleShared0F192F192 layout)
      coefficients weights ()) fun out =>
        value out = Algebra.dot (coefficients.val.map value) (weights.val.map value) := by
  exact RustPackDot.packed_dot_exact _ id () (fun _ => rfl) _ _

theorem complete {α : Type} (layout : ops.HashLayout α) (ctx : α)
    (input sampled folded final : ops.Transcript) (opening : ops.BlakeOpening)
    (low coeff random point weights : alloc.vec.Vec ops.F192)
    (out : alloc.vec.Vec ops.E) (claim initial : ops.F192) (high : Usize)
    (coefficients : ops.coefficients layout ctx opening = ok (low,coeff))
    (samples : ops.samples input 64#usize = ok (random,sampled))
    (height : layout.high_log ctx = ok high)
    (start : verify.closure.Insts.CoreOpsFunctionFnTupleShared1SliceEF192.call
      layout random opening.slices.deref = ok initial)
    (rounds : ops.read_layer sampled high initial = ok (.Ok (point,claim),folded))
    (values : ops.Transcript.next_scalars folded 64#usize = ok (.Ok out,final))
    (table : ops.eq_table_checked point.deref = ok weights)
    (room : low.val.length + point.val.length ≤ Usize.max) :
    spec (verify layout input ctx opening) fun (decision,rest) => rest = final ∧
      if value claim == Algebra.mul (Algebra.dot (coeff.val.map value) (weights.val.map value))
          (Algebra.dot (random.val.map value) (out.val.map wordValue)) then
        ∃ q, decision = .Ok (q,out) ∧ q.val = (low.val ++ point.val).map toWords
      else decision = .Err 1#u8 := by
  unfold verify
  simp only [coefficients, samples, height, bind_ok]
  let finish := fun (result : alloc.vec.Vec ops.E) (p : alloc.vec.Vec ops.F192)
      (c : ops.F192) (rest : ops.Transcript) => do
    let v ← ops.eq_table_checked p.deref
    let w ← ops.packed_dot (verify.closure_1.Insts.CoreOpsFunctionFnTupleShared0F192F192 layout)
      coeff.deref v.deref ()
    let f1 ← verify.closure.Insts.CoreOpsFunctionFnTupleShared1SliceEF192.call layout random result.deref
    let f2 ← ops.F192.Insts.CoreOpsArithMulF192F192.mul w f1
    let equal ← ops.F192.Insts.CoreCmpPartialEqF192.eq c f2
    if equal then
      let count ← low.len + p.len
      let l ← append_point (alloc.vec.Vec.with_capacity ops.E count) low.deref
      let finalPoint ← append_point l p.deref
      ok ((.Ok (finalPoint,result) : core.result.Result _ ops.VerifierError),rest)
    else ok (.Err 1#u8,rest)
  let readMore := fun (p : alloc.vec.Vec ops.F192) (c : ops.F192) (rest : ops.Transcript) => do
    let (r,t3) ← ops.Transcript.next_scalars rest 64#usize
    let cf ← core.result.Result.Insts.CoreOpsTry.branch r
    match cf with
    | .Continue result => finish result p c t3
    | .Break residual =>
      let err ← core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual
        (alloc.vec.Vec ops.E × alloc.vec.Vec ops.E) (core.convert.FromSame ops.VerifierError) residual
      ok (err,t3)
  change spec (do
    let f ← verify.closure.Insts.CoreOpsFunctionFnTupleShared1SliceEF192.call layout random opening.slices.deref
    let (r,t2) ← ops.read_layer sampled high f
    let cf ← core.result.Result.Insts.CoreOpsTry.branch r
    match cf with
    | .Continue val => let (p,c) := val; readMore p c t2
    | .Break residual =>
      let err ← core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual
        (alloc.vec.Vec ops.E × alloc.vec.Vec ops.E) (core.convert.FromSame ops.VerifierError) residual
      ok (err,t2)) _
  simp only [start, bind_ok, rounds]
  change spec (do
    let cf ← core.result.Result.Insts.CoreOpsTry.branch
      (.Ok (point,claim) : core.result.Result _ ops.VerifierError)
    match cf with
    | .Continue val => let (p,c) := val; readMore p c folded
    | .Break residual =>
      let err ← core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual
        (alloc.vec.Vec ops.E × alloc.vec.Vec ops.E) (core.convert.FromSame ops.VerifierError) residual
      ok (err,folded)) _
  simp only [core.result.Result.Insts.CoreOpsTry.branch, bind_ok]
  change spec (readMore point claim folded) _
  unfold readMore
  rw [values]
  change spec (Aeneas.Std.bind (ok ((.Ok out : core.result.Result _ ops.VerifierError), final)) _) _
  rw [bind_ok]
  change spec (do
    let cf ← core.result.Result.Insts.CoreOpsTry.branch
      (.Ok out : core.result.Result _ ops.VerifierError)
    match cf with
    | .Continue result => finish result point claim final
    | .Break residual =>
      let err ← core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual
        (alloc.vec.Vec ops.E × alloc.vec.Vec ops.E) (core.convert.FromSame ops.VerifierError) residual
      ok (err,final)) _
  simp only [core.result.Result.Insts.CoreOpsTry.branch, bind_ok]
  change spec (finish out point claim final) _
  unfold finish
  change spec (Aeneas.Std.bind (ops.eq_table_checked point.deref) _) _
  rw [table, bind_ok]
  apply spec_bind (weight_dot layout coeff.deref weights.deref)
  intro weight hw
  apply spec_bind (sample_dot layout random out.deref)
  intro evaluate he
  obtain ⟨product, hm, hp⟩ := RustWide.mul_correct weight evaluate
  change spec (Aeneas.Std.bind (RustWide.mul weight evaluate) _) _
  rw [hm, bind_ok]
  change spec (Aeneas.Std.bind (ok (value claim == value product)) _) _
  rw [bind_ok]
  change value product = Algebra.mul (value weight) (value evaluate) at hp
  have coh : coeff.deref.val = coeff.val := by simp [alloc.vec.Vec.deref]
  have weh : weights.deref.val = weights.val := by simp [alloc.vec.Vec.deref]
  rw [coh, weh] at hw
  have exh : out.deref.val = out.val := by simp [alloc.vec.Vec.deref]
  rw [exh] at he
  rw [hp, hw, he]
  split
  · apply spec_bind (Usize.add_spec (x := low.len) (y := point.len) (by simpa using room))
    intro count _
    have lowView : low.deref.val = low.val := by simp [alloc.vec.Vec.deref]
    have pointView : point.deref.val = point.val := by simp [alloc.vec.Vec.deref]
    apply spec_bind (output_exact low.deref (alloc.vec.Vec.with_capacity ops.E count) (by
      simpa [lowView, alloc.vec.Vec.with_capacity, alloc.vec.Vec.new] using low.property))
    intro left hleft
    have sz : left.val.length + point.deref.val.length ≤ Usize.max := by
      simpa [hleft, lowView, pointView, alloc.vec.Vec.with_capacity, alloc.vec.Vec.new] using room
    apply spec_bind (output_exact point.deref left sz)
    intro combined hcombined
    simp [spec_ok, hcombined, hleft, lowView, pointView, alloc.vec.Vec.with_capacity, alloc.vec.Vec.new]
  · simp [spec_ok]

end
end RustPackTape
