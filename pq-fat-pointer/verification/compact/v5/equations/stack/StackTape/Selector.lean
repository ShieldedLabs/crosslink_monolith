module
public import StackTape.Message
@[expose] public section
namespace RustStackTape
open Aeneas Aeneas.Std Result WP FlatSpec FlatProtocol
open Compact.Portable Compact.Portable.NativeInitial
open RustStackIntro (Message refEvent)
set_option maxHeartbeats 1250000

variable {raw : Bytes} {last : Cursor} {t : ReaderNonce.T} {es : List Event}

theorem selector (xs : List ops.F192) (v : alloc.vec.Vec ops.F192) (n : Usize)
    (pending : Pending raw last t (choices xs ++ es)) (span : v.val.length + xs.length = n.val) :
    read_sumcheck_loop0 t n v ⦃ out =>
      out.2.val = v.val ++ xs ∧ Pending raw last out.1 es ⦄ := by
  induction xs generalizing t v with
  | nil =>
    have stop : ¬ v.len < n := by
      change ¬ v.len.val < n.val
      scalar_tac
    rw [read_sumcheck_loop0.eq_def]
    simp [stop,spec_ok]
    exact pending
  | cons x xs ih =>
    have go : v.len < n := by
      change v.len.val < n.val
      scalar_tac
    obtain ⟨u,call,post⟩ := drawn pending
    rw [read_sumcheck_loop0.eq_def,ite_eq_left go]
    simp only [call,bind_ok,uncurry_apply_pair,converted]
    apply spec_bind (alloc.vec.Vec.push_spec v x (by scalar_tac))
    intro added ha
    have next : added.val.length + xs.length = n.val := by
      simp only [ha,List.length_append,List.length_singleton]
      simp only [List.length_cons] at span
      omega
    apply spec_mono (ih added post next)
    rintro ⟨rest,picked⟩ ⟨hp,hr⟩
    exact ⟨by simpa only [ha,List.append_assoc,List.singleton_append] using hp,hr⟩

theorem passed {A B : Type} {cmd : Result A} {f : A → Result B} {v : B}
    (h : Aeneas.Std.bind cmd f = ok v) :
    ∃ a, cmd = ok a ∧ f a = ok v := by
  cases cmd using Result.cases with
  | ret a => exact ⟨a,rfl,by simpa using h⟩
  | vis => simp at h
  | div => simp at h

abbrev TapeResult := core.result.Result ops.Reduction SumcheckError
abbrev TypedResult := core.result.Result RustStackIntro.ops.Reduction RustStackIntro.SumcheckError

inductive Same : TypedResult → TapeResult → Prop
  | accepted (r : ops.Reduction) : Same (.Ok r) (.Ok r)
  | rejected (e : ops.RoundError) : Same (.Err (.Round e)) (.Err (.Round e))

end RustStackTape
