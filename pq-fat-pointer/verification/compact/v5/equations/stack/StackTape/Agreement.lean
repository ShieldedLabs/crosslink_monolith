module
import all TapeBufferReader
public import StackTape.Lockstep

/-! Relate the physical controller to the independent arithmetic prefix
    on every suffix. If a round rejects, the pending trace starts just
    after that round. In particular, later rounds were never consumed. -/
@[expose] public section
namespace RustStackTape
open Aeneas Aeneas.Std Result WP FlatSpec FlatProtocol
open Compact.Portable Compact.Portable.NativeInitial
open RustStackIntro (Message refEvent checked specification)
open RustReduction (value successive)
set_option maxHeartbeats 1850000

variable {raw : Bytes} {last : Cursor} {t : ReaderNonce.T}

theorem blocks {xs ys : List Message}
    (same : xs.flatMap Message.events = ys.flatMap Message.events) : xs = ys := by
  induction xs generalizing ys with
  | nil =>
    cases ys with
    | nil => rfl
    | cons => simp [Message.events] at same
  | cons x xs ih =>
    cases ys with
    | nil => simp [Message.events] at same
    | cons y ys =>
      cases x
      cases y
      simp [Message.events] at same
      obtain ⟨rfl,rfl,rfl,rfl,eq⟩ := same
      rw [ih eq]

def Reference (rho : ops.F192) (xs : List ops.F192) (ms : List Message)
    (v : TapeResult) : Prop :=
  ∀ es : List Event,
    let ref := (specification (xs.map value) 0 []).run (ms.flatMap refEvent ++ es)
    match v with
    | .Err _ => ref = none
    | .Ok r =>
      ref = some ((value r.claim,(r.point.val.map value).reverse),es) ∧
      r.selector.val = xs ∧ r.weights.val.map value = successive (value rho) 11008 1

structure Answer (raw : Bytes) (last : Cursor) (rho : ops.F192) (xs : List ops.F192)
    (ms : List Message) (v : TapeResult) (u : ReaderNonce.T) : Prop where
  reference : Reference rho xs ms v
  pending : Pending raw last u ((checked xs ms 0).2.flatMap refEvent)
  exact : match v with
    | .Ok _ => Live raw u last
    | .Err e => ∃ why, e = .Round why

theorem agreement (rho : ops.F192) (xs : List ops.F192) (ms : List Message) (n : Usize)
    (pending : Pending raw last t (trace rho xs ms))
    (size : xs.length = n.val) (count : ms.length = n.val) :
    read_sumcheck t n ⦃ out => Answer raw last rho xs ms out.1 out.2 ⦄ := by
  obtain ⟨⟨v,left⟩,run,init,_,_,_,_,after⟩ := TapeBufferReader.found
    (RustStackIntro.read_checked rho xs ms n [] size count)
  simp only [List.append_nil,List.cons_append] at run after
  have expected (es : List Event) := RustStackIntro.agreement rho xs ms n [] es size count
  have pair := lockstep rho xs ms n pending size count run
  apply spec_mono pair
  rintro ⟨a,u⟩ ⟨same,rest⟩
  obtain ⟨ys,unread,more⟩ := rest
  have stop := blocks (unread.symm.trans after)
  subst ys
  refine ⟨?_,more,?_⟩
  · intro es
    have ref := expected es
    simp only [List.append_nil,List.cons_append] at ref
    rw [show RustStackIntro.read_sumcheck _ n = _ from run,spec_ok] at ref
    cases same with
    | accepted => exact ⟨ref.1,ref.2.2⟩
    | rejected => exact ref
  · cases same with
    | rejected e => exact ⟨e,rfl⟩
    | accepted =>
      have ref := expected []
      simp only [List.append_nil,List.cons_append] at ref
      rw [show RustStackIntro.read_sumcheck _ n = _ from run,spec_ok] at ref
      have empty : left = [] := ref.2.1
      have all : (checked xs ms 0).2 = [] := blocks (after.symm.trans empty)
      rw [all,List.flatMap_nil] at more
      exact more.done

end RustStackTape
