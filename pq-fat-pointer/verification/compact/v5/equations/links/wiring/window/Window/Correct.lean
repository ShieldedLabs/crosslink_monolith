module
public import Window.Finish
@[expose] public section
namespace RustEval.Window
open Aeneas Aeneas.Std Result ScalarBridge RustEval.Lookup FatPointer Wiring
open scoped FlatTranspose
noncomputable section

def launch (m : Machine) (p q : List E) (c : Col → E) (a : Piece) := do
  let t ← worker m.toBackend p q a
  inspect m t c

/-- The same witness works across the two hosts. All commands are executed
through the indexed Aeneas sink. The iterator and rayon boundaries use
the mathematical chunk, list and partition models. -/
theorem host_agreement (s : FlatSpec.Statement) (r : FlatSpec.Roster s)
    (hs : FlatSpec.Bytes) (p q : List E) (c : Col → E) (ps : List Piece)
    (schedule : selected s r hs = ps.map plan)
    (hp : p.length = (FlatProtocol.shape s.signers.card).logCalls)
    (hq : q.length = (FlatProtocol.shape s.signers.card).logCalls) :
    ∃ ts, List.Forall₂ (fun a t =>
      launch laptopX86 p q c a = ok ((checked t c).map toList) ∧
      launch laptopApple p q c a = ok ((checked t c).map toList)) ps ts ∧
      ∀ z, Reduced c ts z ↔
      FlatProtocol.Algebra.linkMap s r hs (p.map scalar) (columns c) (q.map scalar) = z.map encode := by
  obtain ⟨ts,ht,eq⟩ := workers x86 s r hs p q c ps schedule hp hq
  have bound := fits_shape s r hs p q ps schedule hp hq
  refine ⟨ts,?_,eq⟩
  have pl : 10 ≤ p.length := hp.symm ▸ le_max_left ..
  have ql : 10 ≤ q.length := hq.symm ▸ le_max_left ..
  clear eq schedule
  induction ht with
  | nil => exact .nil
  | @cons a t as' ts h _ ih =>
    have ha := bound a (by simp)
    rw [worker_ok x86 p q a pl ql ha] at h
    have run (m : Machine) : launch m p q c a = ok ((checked t c).map toList) := by
      rw [launch,worker_ok m.toBackend p q a pl ql ha,h,bind_tc_eq,bind_ok,inspect_ok]
    exact .cons ⟨run _,run _⟩ (ih (fun x hx => bound x (by simp [hx])))
end
end RustEval.Window
