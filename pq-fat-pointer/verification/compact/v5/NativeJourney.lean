module
import all Init.Control.State
import all Init.Control.Option
public import NativeSuffix

/-! Prefix locality extends through dependent sparse traversals, for
    arbitrary inputs and arbitrary peer choices at each level. -/
@[expose] public section
namespace Compact.Portable.ReaderOpening
open FlatSpec FlatProtocol MerkleFrontier

set_option maxHeartbeats 1050000

theorem request (r : Request) :
    Suffix (fill (ReaderLeaves.back 32) r) (fill (takeBack 32) r) := by
  unfold fill
  cases r.peer with
  | some b => exact (Suffix.pure b).bind fun y => Suffix.pure _
  | none => exact (back_exact 32).bind fun y => Suffix.pure _

theorem journey (d : Nat) (xs : List Node) :
    Suffix (visit (ReaderLeaves.back 32) parentHash d xs)
      (visit (takeBack 32) parentHash d xs) := by
  induction d generalizing xs with
  | zero => exact Suffix.pure (xs,[])
  | succ d ih =>
    rw [visit,visit]
    apply (Suffix.mapM request (scan xs)).bind
    intro pairs
    apply (ih _).bind
    rintro ⟨top,history⟩
    exact Suffix.pure _

theorem observe_exact (v : FlatProtocol.Level) (qs : List Nat) :
    Suffix (observe v qs) (inspect takeBack v qs) := by
  have leaves : Suffix (fetch (ReaderLeaves.back (8*v.words)) (positions qs))
      (fetch (takeBack (8*v.words)) (positions qs)) := by
    unfold fetch
    apply Suffix.mapM
    intro q
    exact (back_exact _).bind fun x => Suffix.pure (q,x)
  unfold observe inspect
  apply leaves.bind
  intro rows
  exact (journey _ _).bind fun trace => Suffix.pure _

end Compact.Portable.ReaderOpening
