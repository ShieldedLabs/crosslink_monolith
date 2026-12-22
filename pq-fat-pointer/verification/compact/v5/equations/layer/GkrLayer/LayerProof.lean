module
public import GkrLayer.Funs
@[expose] public section
namespace RustGkrLayer
open Aeneas Aeneas.Std Aeneas.Std.WP Result
open FlatProtocol FlatProtocol.Algebra ScalarBridge

def convert (m : Message) : List Event :=
  let n := fun (x : E) => RustWide.ofE x
  [.value (n m.a), .value (n m.c), .challenge (n m.t)]

theorem converted (x : E) :
    from_scalar (asE (RustWide.ofE x)) = ok (RustWide.ofE x) := by
  cases x
  rfl

theorem canonical (x : E) : RustWide.toE (RustWide.ofE x) = x := by
  cases x
  rfl

theorem layer_loop (rs : List Message) (s : E) (point : alloc.vec.Vec ops.F192)
    (n : Usize) (suffix : ops.Transcript) (hn : n.val = rs.length)
    (space : point.val.length + rs.length ≤ Usize.max) :
    spec (read_layer_loop (rs.flatMap convert ++ suffix) (RustWide.ofE s) point n)
      (fun (result, rest) =>
        rest = suffix ∧
          ∃ p c, result = .Ok (p,c) ∧
            p.val = point.val ++ rs.map (fun m => RustWide.ofE m.t) ∧
            scalar (RustWide.toE c) = fold (rs.map decoded) (scalar s)) := by
  induction rs generalizing s point n with
  | nil =>
    have h : n = 0#usize := UScalar.eq_of_val_eq hn
    subst n
    rw [read_layer_loop.eq_def]
    simp only [List.flatMap_nil, List.nil_append, bne_self_eq_false,
      Bool.false_eq_true, ite_false, spec_ok]
    exact ⟨trivial, point, RustWide.ofE s, rfl, by simp, by simp [fold, canonical]⟩
  | cons m rs ih =>
    have nonzero : n ≠ 0#usize := by
      intro h
      rw [h] at hn
      simp at hn
    have test : (n != 0#usize) = true := by simp [nonzero]
    rw [read_layer_loop.eq_def]
    simp [test, List.flatMap_cons, convert,
      List.cons_append, List.nil_append, ops.Transcript.next_scalar,
      ops.Transcript.sample, bind_ok, core.result.Result.Insts.CoreOpsTry.branch,
      converted]
    change spec (do
      let _ ← RustWide.add (RustWide.ofE s) (RustWide.ofE m.c)
      let _ ← RustWide.mul (RustWide.ofE m.t) (RustWide.ofE m.c)
      let _ ← RustWide.add _ _
      let _ ← RustWide.mul (RustWide.ofE m.t) _
      let _ ← RustWide.add (RustWide.ofE m.a) _
      _) _
    rw [RustWide.add_ok, bind_ok, RustWide.times_ok, bind_ok, RustWide.add_ok, bind_ok,
        RustWide.times_ok, bind_ok, RustWide.add_ok, bind_ok]
    simp only [canonical]
    apply spec_bind (alloc.vec.Vec.push_spec point (RustWide.ofE m.t) (by
      simp only [List.length_cons] at space
      omega))
    intro p hp
    have one_le : (1#usize).val ≤ n.val := by simp [hn]
    apply spec_bind (Usize.sub_spec (x := n) (y := 1#usize) one_le)
    intro k hk
    have hlen : k.val = rs.length := by scalar_tac
    have hspace : p.val.length + rs.length ≤ Usize.max := by
      simp [hp]
      simp only [List.length_cons] at space
      omega
    apply spec_mono (ih (roundStep s m) p k hlen hspace)
    rintro ⟨result, rest⟩ ⟨hs,p',c,hr,hp',hc⟩
    refine ⟨hs,p',c,hr,?_,?_⟩
    · simpa only [hp, List.map_cons, List.append_assoc, List.singleton_append] using hp'
    · have step := fold_correct [m] s
      simp only [List.map_singleton, fold, List.foldl_cons, List.foldl_nil] at step
      simpa only [fold, List.map_cons, List.foldl_cons, step] using hc

theorem layer (rs : List Message) (s : E) (n : Usize) (suffix : ops.Transcript)
    (hn : n.val = rs.length) :
    spec (read_layer (rs.flatMap convert ++ suffix) n (RustWide.ofE s))
      (fun (result, rest) =>
        rest = suffix ∧
          ∃ p c, result = .Ok (p,c) ∧
            p.val = rs.map (fun m => RustWide.ofE m.t) ∧
            scalar (RustWide.toE c) = fold (rs.map decoded) (scalar s)) := by
  unfold read_layer
  apply spec_mono (layer_loop rs s _ n suffix hn (by
    simp [alloc.vec.Vec.with_capacity, alloc.vec.Vec.new]
    scalar_tac))
  rintro ⟨res,rest⟩ ⟨hs,p,c,hr,hp,hc⟩
  exact ⟨hs,p,c,hr,hp,hc⟩


theorem layer_failed_first (n : Usize) (nonzero : n ≠ 0#usize)
    (claim : ops.F192) (point : alloc.vec.Vec ops.F192)
    (err : ops.VerifierError) (tail : ops.Transcript) :
    read_layer_loop (.failed err :: tail) claim point n = ok (.Err err, tail) := by
  have ht : (n != 0#usize) = true := by simp [nonzero]
  rw [read_layer_loop.eq_def]
  simp [ht, ops.Transcript.next_scalar, bind_ok, core.result.Result.Insts.CoreOpsTry.branch,
    core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual]

theorem layer_failed_second (n : Usize) (nonzero : n ≠ 0#usize)
    (claim : ops.F192) (point : alloc.vec.Vec ops.F192)
    (a : E) (err : ops.VerifierError) (tail : ops.Transcript) :
    read_layer_loop (.value (RustWide.ofE a) :: .failed err :: tail) claim point n =
      ok (.Err err, tail) := by
  have ht : (n != 0#usize) = true := by simp [nonzero]
  rw [read_layer_loop.eq_def]
  simp [ht, ops.Transcript.next_scalar, bind_ok, core.result.Result.Insts.CoreOpsTry.branch,
    core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual,
    converted]

end RustGkrLayer
