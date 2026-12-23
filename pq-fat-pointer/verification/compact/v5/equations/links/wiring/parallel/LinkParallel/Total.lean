module
public import LinkParallel.Order
@[expose] public section
namespace LinkParallel
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup FlatProtocol FlatSpec
open RustEval.Window
open Compact.Portable RustLinksTape FatPointer.Wiring
open NativeWire (Point Ctx Reply Output Coefficients pack reply)
open WordDigits (Job)
open scoped FlatTranspose
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 500000

theorem possible (f : Run) (xs : List Job) (h : ∀ x ∈ xs,∃ v,f x = ok v) :
    Reduced f xs (reply (fold f xs)) := by
  induction xs with
  | nil => exact .empty
  | cons x xs ih =>
    obtain ⟨v,hv⟩ := h x (by simp)
    have one := Reduced.one hv
    have tail := ih (fun x hx => h x (by simp [hx]))
    rw [cons,hv]
    cases v with
    | none => exact Reduced.cancel (ys := xs) one
    | some z =>
      cases e : fold f xs with
      | none =>
        rw [e] at tail
        exact Reduced.reorder List.perm_append_comm (Reduced.cancel (ys := [x]) tail)
      | some a =>
        rw [e] at tail
        exact Reduced.join one tail (joined (LinkRun.recover z) a)

def run (m : Machine) (ctx : Ctx) (selector columns reversed : Point) : Run :=
  DigestWindow.work m ctx (NativeWire.expected (NativeWire.elems selector))
    (NativeWire.expected (NativeWire.elems reversed))
    (LinkRun.asColumns (NativeWire.point columns))

def jobs (ctx : Ctx) := ctx.paths.val.zipIdx

theorem total (m : Machine) (ctx : Ctx) (i : Input) (h : NativeInstance.Matches ctx i)
    (selector columns reversed : Point)
    (hs : selector.val.length = (shape i.s.signers.card).logCalls)
    (hp : reversed.val.length = (shape i.s.signers.card).logCalls) :
    ∀ a ∈ jobs ctx, ∃ v,run m ctx selector columns reversed a = ok v := by
  intro a ha
  have hx : a.1 ∈ ctx.paths.val := by
    unfold jobs at ha
    simpa using List.mem_map_of_mem (f := Prod.fst) ha
  have hj : WordDigits.args ctx a ∈ NativeWire.jobs ctx := by
    rw [←WordDigits.order]
    exact List.mem_map_of_mem ha
  rw [run,DigestWindow.worker m ctx i h _ _ _ _ hx,WordDigits.worker m ctx i h _ _ _ _ hx,
    NativeWire.work_ok]
  exact NativeWire.total m ctx i h _ _ _
    (by simpa [NativeWire.elems,NativeWire.point]) (by simpa [NativeWire.elems,NativeWire.point]) _ hj

theorem sequential (m : Machine) (ctx : Ctx) (i : Input) (h : NativeInstance.Matches ctx i)
    (selector columns reversed : Point)
    (hs : selector.val.length = (shape i.s.signers.card).logCalls)
    (hp : reversed.val.length = (shape i.s.signers.card).logCalls) :
    DigestWindow.evaluate m ctx selector columns reversed =
      ok (reply (fold (run m ctx selector columns reversed) (jobs ctx))) := by
  have width := NativeWire.shape_bound i
  have eq := gather _ _ (total m ctx i h selector columns reversed hs hp)
  unfold run jobs at eq
  rw [DigestWindow.evaluate,NativeWire.prepare_ok selector (by omega),bind_ok,
    NativeWire.prepare_ok reversed (by omega),bind_ok,eq,bind_ok]
  rfl
end
end LinkParallel
