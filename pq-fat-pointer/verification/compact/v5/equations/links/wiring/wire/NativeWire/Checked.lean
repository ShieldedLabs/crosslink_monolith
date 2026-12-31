module
public import NativeWire.Output
@[expose] public section
namespace NativeWire
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup FlatProtocol FlatSpec
open Compact.Portable RustPilot RustLinksTape RustEval.Window FatPointer.Wiring
open RustPackDot (value)
open scoped FlatTranspose
noncomputable section
set_option maxRecDepth 2048

theorem total (m : Machine) (ctx : Ctx) (i : Input) (h : NativeInstance.Matches ctx i)
    (p q : List E) (c : Col → E)
    (hp : p.length = (shape i.s.signers.card).logCalls)
    (hq : q.length = (shape i.s.signers.card).logCalls) :
    ∀ s ∈ jobs ctx, ∃ v, NativePlan.dispatch m p q c s = ok v := by
  have lo : 10 ≤ p.length := hp.symm ▸ le_max_left ..
  have hi : 10 ≤ q.length := hq.symm ▸ le_max_left ..
  rw [jobs_ok ctx i h]
  obtain ⟨ps,he,hr⟩ := NativePlan.gathered p q lo hi (NativePlan.inputs i.s i.r (bytes i.hints))
  rw [NativePlan.all_plans] at he
  exact all_ok m p q c _ ps hr lo hi (fits_shape _ _ _ _ _ ps he hp hq)

/-- The accepted context supplies signer order, key and hints. Both error
and success branches are preserved. Each equality table uses the actual
extracted checked callback, on the 10-bit low and remaining high slices. -/
theorem checked (m : Machine) (host : m = laptopX86 ∨ m = laptopApple)
    (ctx : Ctx) (i : Input) (h : NativeInstance.Matches ctx i)
    (selector columns reversed : Point)
    (hs : selector.val.length = (shape i.s.signers.card).logCalls)
    (hc : columns.val.length = 18)
    (hp : reversed.val.length = (shape i.s.signers.card).logCalls) :
    ∃ out, evaluate m ctx selector columns reversed = ok out ∧
      decode out = (PathLink.tables (PathVector.view ctx.paths)).links i.s i.r (bytes i.hints)
        (selector.val.map value) (columns.val.map value) (reversed.val.map value) := by
  have width := shape_bound i
  obtain ⟨out,ho,hd⟩ := closure m ctx selector columns reversed (by omega) (by omega)
    (total m ctx i h _ _ _ (by simpa [elems,point]) (by simpa [elems,point]))
  rw [jobs_ok ctx i h] at hd
  refine ⟨out,ho,?_⟩
  rw [hd,h.paths,PathLink.links]
  have pair := NativePlan.callback i.s i.r (bytes i.hints) (point selector)
    (point columns) (point reversed) (by simpa [point]) (by simpa [point]) (by simpa [point])
  rcases host with rfl|rfl
  · exact pair.1
  · exact pair.2

theorem rejected (out : Reply) : decode out = none ↔ ∃ err, out = .Err err := by
  cases out <;> simp [decode]

theorem accepted (out : Reply) (bias : Nat) (ws : Vector Nat 18) :
    decode out = some (bias,ws) ↔
      ∃ b w, out = .Ok (b,w) ∧ value b = bias ∧ w.val.map value = ws.toList := by
  cases out with
  | Err e => simp [decode]
  | Ok u =>
    obtain ⟨b,w⟩ := u
    simp [decode,← values_list,Vector.toList_inj]
end
end NativeWire
