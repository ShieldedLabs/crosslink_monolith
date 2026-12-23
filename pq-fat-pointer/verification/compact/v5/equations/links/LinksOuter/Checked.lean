module
public import LinksOuter.Handoff
public import RustSignature.Native

/-! Instantiate the projected reader with the concrete finite wiring model.
    Matching the callback here is an extensional specialization in Lean. The
    proof below removes that side condition for the extracted call. -/
@[expose] public section
namespace RustLinksOuter
open Aeneas Aeneas.Std Result alloc.vec FlatSpec FlatProtocol
open Compact.Portable Compact.Portable.NativeInitial RustPilot
open RustEval.Window
open RustPackDot (value)
noncomputable section
set_option maxHeartbeats 1700000
set_option maxRecDepth 2048

open Classical in
@[instance_reducible] def wired (m : Machine) (ctx : RustInstance.Instance) : Reader where
  evaluate paths rand point columns key table :=
    if table = RustEqChecked.eq_table_checked then
      RustSignature.evaluate m { ctx with paths := Vec.from paths.val paths.property, key := key }
        rand columns.to_slice point
    else fail .panic

abbrev checkedCallback (m : Machine) (ctx : RustInstance.Instance) :=
  @callback (wired m ctx)

def run (m : Machine) (ctx : RustInstance.Instance) (t : ops.Transcript) :=
  @verify (wired m ctx) t (embed ctx)

theorem call (m : Machine) (ctx : RustInstance.Instance)
    (rand : Vec ops.F192) (columns : Row) (q : Slice ops.F192) :
    (checkedCallback m ctx).call_once (embed ctx,rand,columns) q =
      RustSignature.evaluate m ctx rand.deref columns.to_slice q := by
  rw [checkedCallback,@invoke (wired m ctx)]
  have paths : Vec.from ctx.paths.deref.val ctx.paths.deref.property = ctx.paths := by
    apply Vec.ext
    rw [Vec.from_val,Vec.deref,Slice.from_val]
  unfold wired
  dsimp only
  rw [ite_eq_left rfl,paths]

theorem checked (m : Machine) (host : m = laptopX86 ∨ m = laptopApple)
    {raw : Bytes} {last : Cursor} {t : ops.Transcript} {tail : List Event}
    {i : Input} {ctx : RustInstance.Instance} (formed : NativeInstance.Matches ctx i)
    (p c : List Nat) (np : p.length = (shape i.s.signers.card).logCalls) (nc : c.length = 18)
    (pending : Pending raw last t (p.map Event.challenge ++ c.map Event.challenge ++ tail)) :
    ∃ (n : Usize) (rand : Vec ops.F192) (columns : Row) (u : ops.Transcript),
      n.val = (shape i.s.signers.card).logCalls ∧
      rand.val.map value = p ∧ columns.val.map value = c ∧
      Pending raw last u tail ∧
      run m ctx t = RustLinksTape.verify_dot (checkedCallback m ctx) u n (embed ctx,rand,columns) ∧
      ∀ q : Slice ops.F192, q.val.length = (shape i.s.signers.card).logCalls →
        ∃ out, (checkedCallback m ctx).call_once (embed ctx,rand,columns) q = ok out ∧
          NativeWire.decode out = (PathLink.tables (PathVector.view ctx.paths)).links i.s i.r
            (bytes i.hints) p c (q.val.map value) := by
  let _ : Reader := wired m ctx
  obtain ⟨n,rand,columns,u,log,sel,col,next,eq⟩ := handoff formed p c np nc pending
  refine ⟨n,rand,columns,u,log,sel,col,next,eq,?_⟩
  intro q hq
  have hs : rand.deref.val.map value = p := by rw [Vec.deref,Slice.from_val,sel]
  have hc : columns.to_slice.val.map value = c := by rw [Std.Array.to_slice,Slice.from_val,col]
  obtain ⟨out,eval,agree⟩ := RustSignature.checked m host ctx i formed rand.deref columns.to_slice q
    (by rw [← np,← hs,List.length_map]) (by simpa only [List.length_map,nc] using congrArg List.length hc) hq
  rw [hs,hc] at agree
  exact ⟨out,(call m ctx rand columns q).trans eval,agree⟩

end
end RustLinksOuter
