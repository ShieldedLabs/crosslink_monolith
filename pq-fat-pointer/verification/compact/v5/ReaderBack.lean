module
import all Init.Control.State
import all Init.Control.Option
public import ReaderDigest

/-! Native back-cursor reads, accounting and correspondence with takeBack. -/
@[expose] public section
namespace Compact.Portable.ReaderTranscript
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol TapeBuffer RustNonce ReaderNonce
set_option maxHeartbeats 600000

private def advance {α : Type} (t : T) (n : Usize) (o : Option (α × Slice U8)) :
    Result (Reply α) := do
  match o with
  | none => ok (.Err .ProofExhausted,t)
  | some (token,rest) =>
    let count ← t.path_bytes + n
    ok (.Ok token,{t with proof := rest, path_bytes := count})

private theorem row_step (t : T) (n : Usize) (o : Option (Slice U8 × Slice U8))
    (eq : RustRoster.tape_back t.proof n = ok o) :
    transcript.Transcript.back t n = advance t n o := by
  rcases o with _ | ⟨d,r⟩
  · simp [transcript.Transcript.back,compact.tape_back,eq,core.option.Option.ok_or,
      core.result.Result.Insts.CoreOpsTry.branch,
      core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual,
      core.convert.FromSame.from,advance]
  · simp [transcript.Transcript.back,compact.tape_back,eq,core.option.Option.ok_or,
      core.result.Result.Insts.CoreOpsTry.branch,advance]

private theorem sibling_step (t : T) (o : Option (Root × Slice U8))
    (eq : RustRoster.tape_sibling t.proof = ok o) :
    transcript.Transcript.sibling t = advance t 32#usize o := by
  rcases o with _ | ⟨d,r⟩
  · simp [transcript.Transcript.sibling,compact.tape_sibling,eq,core.option.Option.ok_or,
      core.result.Result.Insts.CoreOpsTry.branch,
      core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual,
      core.convert.FromSame.from,advance]
  · have size : d.to_slice.len = 32#usize := by
      apply UScalar.eq_of_val_eq
      simp
    simp [transcript.Transcript.sibling,compact.tape_sibling,eq,core.option.Option.ok_or,
      core.result.Result.Insts.CoreOpsTry.branch,lift,size,advance]

/-- Raw single-slice behavior covers every length including zero. The
    bound is an invariant of the incoming state, independent of the request. -/
def BackExit {α : Type} (t : T) (n : Nat) (decode : α → Bytes) (out : Reply α) : Prop :=
  match out.1 with
  | .Err e => e = .ProofExhausted ∧ out.2 = t ∧ (bytes t.proof).length < n
  | .Ok token =>
      TapeCursor.cutBack (bytes t.proof) n = some (decode token,bytes out.2.proof) ∧
      out.2.path_bytes.val = t.path_bytes.val + n ∧ Bounded out.2 ∧
      out.2.sponge = t.sponge ∧ out.2.read = t.read ∧ out.2.checked = t.checked

private theorem advance_exact {α : Type} (t : T) (bound : Bounded t) (n : Usize)
    (decode : α → Bytes) (o : Option (α × Slice U8))
    (h : o.map (fun z => (decode z.1,bytes z.2)) = TapeCursor.cutBack (bytes t.proof) n.val) :
    advance t n o ⦃ out => BackExit t n.val decode out ⦄ := by
  rcases o with _ | ⟨d,rest⟩
  · unfold TapeCursor.cutBack at h
    split at h
    · contradiction
    · rw [advance,spec_ok]
      exact ⟨rfl,rfl,by omega⟩
  · have token := h.symm
    unfold TapeCursor.cutBack at h
    split at h
    · simp only [Option.map_some,Option.some.injEq,Prod.mk.injEq] at h
      unfold Bounded at bound
      rw [advance]
      apply spec_bind (Usize.add_spec (by omega : t.path_bytes.val + n.val ≤ Usize.max))
      intro count amount
      rw [spec_ok]
      refine ⟨token,amount,?_,rfl,rfl,rfl⟩
      change count.val + (bytes rest).length ≤ Usize.max
      rw [amount,h.2,List.length_take]
      omega
    · contradiction

theorem back_exact (t : T) (bound : Bounded t) (n : Usize) :
    transcript.Transcript.back t n ⦃ out => BackExit t n.val bytes out ⦄ := by
  obtain ⟨o,eq,h⟩ := found (TapeCursor.back t.proof n)
  rw [row_step t n o eq]
  exact advance_exact t bound n bytes o h

theorem sibling_exact (t : T) (bound : Bounded t) :
    transcript.Transcript.sibling t ⦃ out => BackExit t 32 (fun d : Root => bytes d.to_slice) out ⦄ := by
  obtain ⟨o,eq,h⟩ := found (TapeDigest.sibling t.proof)
  rw [sibling_step t o eq]
  exact advance_exact t bound 32#usize (fun d : Root => bytes d.to_slice) o h

/-- Native reads see a single window and cannot detect an arbitrary
    front/back split. The back region must cover this token, or the entire
    unread slice must be short. The latter includes truncation with no front. -/
def BackBudget (c : Cursor) (n : Nat) :=
  n ≤ c.back.length ∨ c.front.length + c.back.length < n

def BackWindow {α : Type} (t : T) (c : Cursor) (n : Nat) (decode : α → Bytes)
    (out : Reply α) : Prop :=
  BackExit t n decode out ∧
    match out.1 with
    | .Err _ => (takeBack n).run c = none
    | .Ok token =>
        let next := { c with back := c.back.drop n }
        (takeBack n).run c = some (decode token,next) ∧ Window out.2 next

private theorem fail_walk (c : Cursor) : (failure : Walk Unit).run c = none := rfl

theorem BackExit.window {α : Type} {t : T} {c : Cursor} {n : Nat} {decode : α → Bytes}
    {out : Reply α} (h : BackExit t n decode out) (w : Window t c)
    (budget : BackBudget c n) : BackWindow t c n decode out := by
  refine ⟨h,?_⟩
  obtain ⟨status,u⟩ := out
  cases status with
  | Err e =>
    change e = .ProofExhausted ∧ u = t ∧ (bytes t.proof).length < n at h
    have short := h.2.2
    rw [w.unread,List.length_append,List.length_reverse] at short
    simp [takeBack,guard,show ¬ n ≤ c.back.length by omega,fail_walk]
  | Ok d =>
    simp only [BackExit] at h
    obtain ⟨cut,_,_,same,_,_⟩ := h
    have enough : n ≤ c.back.length := by
      rcases budget with ok | short
      · exact ok
      · have small : ¬ n ≤ (bytes t.proof).length := by
          rw [w.unread,List.length_append,List.length_reverse]; omega
        rw [TapeCursor.cutBack,ite_eq_right small] at cut
        contradiction
    let token := (c.back.take n).reverse
    let rest := c.front ++ (c.back.drop n).reverse
    have expected : TapeCursor.cutBack (bytes t.proof) n = some (token,rest) := by
      have size : token.length = n := by simp [token,enough]
      rw [← size,TapeCursor.cut_back_iff]
      rw [w.unread]
      unfold token rest
      rw [List.append_assoc,← List.reverse_append,List.take_append_drop]
    obtain ⟨value,tail⟩ := Prod.mk.inj (Option.some.inj (cut.symm.trans expected))
    refine ⟨?_,⟨tail,?_,?_⟩⟩
    · simp [takeBack,guard,enough,value,token]
    · rw [same]; exact w.ready
    · rw [same]; exact w.cached

theorem back_window (t : T) (c : Cursor) (w : Window t c) (bound : Bounded t) (n : Usize)
    (budget : BackBudget c n.val) :
    transcript.Transcript.back t n ⦃ out => BackWindow t c n.val bytes out ⦄ :=
  spec_mono (back_exact t bound n) fun _ h => h.window w budget

theorem sibling_window (t : T) (c : Cursor) (w : Window t c) (bound : Bounded t)
    (budget : BackBudget c 32) :
    transcript.Transcript.sibling t ⦃ out =>
      BackWindow t c 32 (fun d : Root => bytes d.to_slice) out ⦄ :=
  spec_mono (sibling_exact t bound) fun _ h => h.window w budget

end Compact.Portable.ReaderTranscript
