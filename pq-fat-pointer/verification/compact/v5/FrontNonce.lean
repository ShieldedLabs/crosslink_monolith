module
import all Init.Control.State
import all Init.Control.Option
public import FrontIntro

/-!
Connect the checked 17-bit reader to the next query generation.
The successful grind leaves the first challenge in the cache. Only
the byte budget is available until that challenge has been consumed.
-/
@[expose] public section
namespace Compact.Portable.FrontReader
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol ReaderNonce RustNonce ReadStore ReaderTranscript
set_option maxHeartbeats 840000

private theorem failure_run (c : Cursor) : (failure : Walk Unit).run c = none := rfl

theorem grind_bytes {c d : Cursor} (run : grind.run c = some ((),d)) :
    d.front = c.front.drop 24 ∧ d.back = c.back ∧ 24 ≤ c.front.length := by
  by_cases fits : 24 ≤ c.front.length
  · simp [grind,takeFront,guard,fits] at run
    split at run <;> simp [failure_run] at run
    split at run <;> simp [failure_run] at run
    subst d
    exact ⟨rfl,rfl,fits⟩
  · simp [grind,takeFront,guard,fits,failure_run] at run

theorem nonce (t : T) (c : Cursor) (left : Nat) (s : State t c)
    (q : TapeSchedule.Ready (24+left) c) (checked : t.checked = true) :
    transcript.Transcript.grind_check t 17#u32 ⦃ out =>
      match out.1 with
      | .Err _ => grind.run c = none
      | .Ok _ => ∃ d, grind.run c = some ((),d) ∧ State out.2 d ∧ Kept t out.2 ∧
          (left ≤ d.front.length ∨ d.back = []) ⦄ := by
  have ready := q.weaken (Nat.le_add_right 24 left)
  obtain ⟨⟨result,u⟩,run,exit⟩ :=
    found (grind_exact t c.sponge s.window.ready (s.window.clear ready) s.reserve.log.room 17#u32)
  have rel := nonce_log t c s.window ready s.reserve s.tracks checked
  rw [run,spec_ok] at rel ⊢
  cases result with
  | Err e => exact rel
  | Ok y =>
    obtain ⟨d,step,next,opens,cap,track⟩ := rel
    obtain ⟨front,back,fits⟩ := grind_bytes step
    have budget : left ≤ d.front.length ∨ d.back = [] := by
      rw [front,back,List.length_drop]
      exact q.budget.imp_left (by omega)
    have nz : 17#u32 ≠ 0#u32 := by decide
    simp only [GrindExit,nz,ite_false] at exit
    rcases exit with ⟨_,_,_,_,bad⟩ | ⟨x,rest,v,_,len,_,suffix,_,exit⟩
    · cases bad
    split at exit
    · obtain ⟨a,b,r,_,_,out,_⟩ := exit
      have un : u = withSponge (record t rest v) b (some (mixed (rootBytes r))) :=
        congrArg Prod.snd out
      subst u
      refine ⟨d,step,⟨next,?_,cap,track⟩,⟨opens,rfl,rfl⟩,budget⟩
      change t.path_bytes.val + (bytes rest).length ≤ Usize.max
      rw [suffix,List.length_drop]
      exact le_trans (Nat.add_le_add_left (Nat.sub_le ..) _) s.count
    · cases exit

end Compact.Portable.FrontReader
