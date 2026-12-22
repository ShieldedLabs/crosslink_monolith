module
public import Stack.Rounds
@[expose] public section
namespace RustStackIntro
open Aeneas Aeneas.Std Aeneas.Std.WP Result
open FlatProtocol
open RustReduction (value successive)

theorem read_checked (rho : ops.F192) (select : List ops.F192)
    (messages : List Message) (n : Usize) (tail : ops.Transcript)
    (draws : select.length = n.val) (rounds : messages.length = n.val) :
    spec (read_sumcheck (.challenge rho :: challenges select ++ messages.flatMap Message.events ++ tail) n)
      fun (result, unread) =>
        let answer := checked select messages 0
        ∃ initial : ops.Reduction,
          initial.point.val = [] ∧ initial.selector.val = select ∧
          initial.weights.val.map value = successive (value rho) 11008 1 ∧
          outcomeMatches initial answer.1 result ∧
          unread = answer.2.flatMap Message.events ++ tail := by
  unfold read_sumcheck
  simp only [List.cons_append]
  simp [ops.Transcript.sample, RustGkrLayer.ops.Transcript.sample, bind_ok, converted,
    List.append_assoc]
  have empty : (alloc.vec.Vec.with_capacity ops.F192 n).val = [] := rfl
  apply spec_bind (selector select _ n (messages.flatMap Message.events ++ tail) (by simp [empty,draws]))
  rintro ⟨after, picked⟩ ⟨reads,hpick⟩
  simp only [empty, List.nil_append] at hpick
  unfold ops.Reduction.new
  apply spec_bind (RustReduction.new_correct rho picked)
  intro init hi
  obtain ⟨p,w,s,c⟩ := hi
  have picks : init.selector.val = select := by rw [s,hpick]
  have progress : init.selector.val.drop init.point.val.length = select := by simp [p,picks]
  have capacity : init.point.val.length + messages.length ≤ Usize.max := by
    rw [p, rounds]
    scalar_tac
  rw [reads]
  apply spec_mono (round_run messages select init n tail rounds.symm (draws.trans rounds.symm) progress capacity)
  rintro ⟨out, rest⟩ ⟨hout,hrest⟩
  have accepted : outcomeMatches init (checked select messages 0).1 out := by simpa only [c] using hout
  exact ⟨init,p,picks,w,accepted,by simpa only [c] using hrest⟩

end RustStackIntro
