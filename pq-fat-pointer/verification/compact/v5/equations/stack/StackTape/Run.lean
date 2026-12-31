module
public import StackTape.Exit

/-! The first pass supplies the only trace premise. Accepted rounds
    continue at the exact residual front cursor. Failed rounds return
    immediately with their actual unread suffix. -/
@[expose] public section
namespace RustStackTape
open Aeneas Aeneas.Std Result WP FlatSpec FlatProtocol
open Compact.Portable Compact.Portable.NativeInitial
open RustStackIntro (Message specification refEvent)
open RustReduction (value)
set_option maxHeartbeats 1500000

variable {k : Nat} {seed raw root : Bytes} {earlier rest : List Event}
    {b last : Cursor} {digest : Root} {z : alloc.vec.Vec ReaderNonce.E}
    {x : ReaderNonce.E} {t : ReaderNonce.T}

theorem run (n : Usize) (hn : n.val = (shape k).logCalls)
    (observed : Observed k seed raw root earlier digest z x b last rest)
    (live : Live raw t b) :
    read_sumcheck t n ⦃ out =>
      ∃ rho, ∃ xs : List ops.F192, ∃ ms : List Message, ∃ middle tail,
        xs.length = (shape k).logCalls ∧ ms.length = (shape k).logCalls ∧
        Cut (shape k) b last middle rest (trace rho xs ms) tail ∧
        Answer raw middle rho xs ms out.1 out.2 ∧
        Exit (shape k) raw last rest rho xs tail out.1 out.2 ⦄ := by
  obtain ⟨rho,xs,ms,middle,tail,size,count,cut,pending⟩ := prepared observed live
  apply spec_mono (agreement rho xs ms n pending (size.trans hn.symm) (count.trans hn.symm))
  intro out answer
  exact ⟨rho,xs,ms,middle,tail,size,count,cut,answer,exit cut size count answer⟩

theorem reject_iff {rho : ops.F192} {xs : List ops.F192} {ms : List Message}
    {verdict : TapeResult} (h : Answer raw last rho xs ms verdict t) (es : List Event) :
    (∃ e, verdict = .Err (.Round e)) ↔
      (specification (xs.map value) 0 []).run (ms.flatMap refEvent ++ es) = none := by
  cases verdict with
  | Err e =>
    obtain ⟨why,eq⟩ := h.exact
    exact ⟨fun _ => h.reference es,fun _ => ⟨why,congrArg _ eq⟩⟩
  | Ok r =>
    rw [(h.reference es).1]
    simp

end RustStackTape
