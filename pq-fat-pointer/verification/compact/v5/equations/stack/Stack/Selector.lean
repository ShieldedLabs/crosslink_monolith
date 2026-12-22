module
public import Stack.Funs
@[expose] public section
namespace RustStackIntro
open Aeneas Aeneas.Std Aeneas.Std.WP Result

theorem converted (x : ops.F192) : from_scalar (scalarWords (RustGkrLayer.asE x)) = ok x := by
  cases x
  rfl

def challenges (xs : List ops.F192) : ops.Transcript :=
  xs.map RustGkrLayer.Event.challenge

theorem selector (xs : List ops.F192) (v : alloc.vec.Vec ops.F192) (n : Usize)
    (tail : ops.Transcript) (span : v.val.length + xs.length = n.val) :
    spec (read_sumcheck_loop0 (challenges xs ++ tail) n v) fun (rest, picked) =>
      rest = tail ∧ picked.val = v.val ++ xs := by
  induction xs generalizing v with
  | nil =>
    have stop : ¬ v.len < n := by
      change ¬ v.len.val < n.val
      scalar_tac
    rw [read_sumcheck_loop0.eq_def]
    simp [stop, challenges, spec_ok]
  | cons x xs ih =>
    have go : v.len < n := by
      change v.len.val < n.val
      scalar_tac
    rw [read_sumcheck_loop0.eq_def, ite_eq_left go]
    simp [challenges, ops.Transcript.sample, RustGkrLayer.ops.Transcript.sample, bind_ok, converted]
    apply spec_bind (alloc.vec.Vec.push_spec v x (by scalar_tac))
    intro added ha
    have next : added.val.length + xs.length = n.val := by
      simp only [ha, List.length_append, List.length_singleton]
      simp only [List.length_cons] at span
      omega
    apply spec_mono (ih added next)
    rintro ⟨rest,picked⟩ ⟨hr,hp⟩
    exact ⟨hr, by simpa only [ha, List.append_assoc, List.singleton_append] using hp⟩

end RustStackIntro
