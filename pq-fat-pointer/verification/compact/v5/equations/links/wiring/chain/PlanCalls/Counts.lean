module
public import PlanCalls.Signature
@[expose] public section
namespace PlanCost
open FlatProtocol FlatProtocol.Algebra FlatSpec
set_option maxRecDepth 2048

theorem fors_count (pk : Bytes) (packed ht n : Nat) (p : Plan) :
    let z := (forIn [:n] [] (fors pk packed ht)).run p
    z.1.length = n ∧ z.2.count = p.count+n*12 := by
  rw [Std.Legacy.Range.forIn_eq_forIn_range']
  have h := loop (fors pk packed ht) List.length (fun _ => 12) (fun _ => 1)
    (by
      intro a b s
      simp only [fors,bind,ret,climbed,called _ _ _ (by decide : 16 ≤ 64)]
      exact ⟨_,rfl,rfl,trivial⟩) (List.range' 0 n) [] p
  simpa [Std.Legacy.Range.size] using h

theorem steps_count (pk : Bytes) (base c : Nat) (d : Nat) (p : Plan) :
    ((forIn [4-d:4] none (step pk base c)).run p).2.count = p.count+(4-(4-d)) := by
  have h := loop (step pk base c) (fun _ => 0) (fun _ => 1) (fun _ => 0)
    (by
      intro j b s
      cases b <;> simp only [step,bind,ret,copied,called _ _ _ (by decide : 16 ≤ 64)] <;> simp) (List.range' (4-d) (4-(4-d))) none p
  simp [Std.Legacy.Range.forIn_eq_forIn_range',Std.Legacy.Range.size]
  simpa using h.2

theorem clipped (x : Nat) :
    ((FatPointer.Wots.digits x).zipIdx.map (fun a => 4-(4-a.1))).sum = 89 := by
  have h := (FatPointer.Wots.digits_correct x).1
  have hx := h.map (fun d => 4-(4-d))
  have hz : (FatPointer.Wots.digits x).zipIdx.map (fun a => 4-(4-a.1)) =
      (FatPointer.Wots.digits x).map (fun d => 4-(4-d)) := by
    have e : (FatPointer.Wots.digits x).zipIdx.map Prod.fst = FatPointer.Wots.digits x := by simp
    simpa only [List.map_map,Function.comp_def] using congrArg (List.map (fun d => 4-(4-d))) e
  rw [hz,hx.sum_eq]
  decide

theorem chains_count (pk : Bytes) (base x : Nat) (p : Plan) :
    let z := (forIn (FatPointer.Wots.digits x).zipIdx [] (chain pk base)).run p
    z.1.length = 64 ∧ z.2.count = p.count+89 := by
  have h := loop (chain pk base) List.length (fun x => 4-(4-x.1)) (fun _ => 1)
    (by
      rintro ⟨d,c⟩ b s
      simp only [chain,bind,ret,steps_count]
      exact ⟨_,rfl,rfl,trivial⟩) (FatPointer.Wots.digits x).zipIdx [] p
  simpa [clipped,(FatPointer.Wots.digits_cost x).1] using h

theorem layer_count (pk hints : Bytes) (s : Nat × Nat) (x : Nat × Nat) (p : Plan) :
    ∃ t, ((layer pk hints x s).run p).1 = .yield t ∧
      ((layer pk hints x s).run p).2.count = p.count+(110+x.1) := by
  rcases x with ⟨height,l⟩
  simp only [layer,bind,ret,climbed,quad_count,List.length_reverse,
    (chains_count _ _ _ _).1,(chains_count _ _ _ _).2,fixed]
  refine ⟨_,rfl,?_⟩
  rw [show cost 64 3 = 21 by decide]
  omega

theorem layers_count (pk hints : Bytes) (s : Nat × Nat) (p : Plan) :
    ((forIn [8,8,14].zipIdx s (layer pk hints)).run p).2.count = p.count+360 := by
  have h := loop (layer pk hints) (fun _ => 0) (fun x => 110+x.1) (fun _ => 0)
    (by
      intro x b q
      obtain ⟨t,ht,hc⟩ := layer_count pk hints b x q
      exact ⟨_,ht,rfl,hc⟩) [8,8,14].zipIdx s p
  exact h.2

theorem signature_count (id pk hints : Bytes) (p : Plan) :
    ((signature id pk hints).run p).2.count = p.count + 561 := by
  rw [signature_eq]
  simp only [bind,fixed,layers_count,quad_count,List.length_reverse,
    (fors_count _ _ _ _ _).1,(fors_count _ _ _ _ _).2,copied,
    called _ _ _ (by decide : 48 ≤ 64),called _ _ _ (by decide : 32 ≤ 64)]
  rw [show cost 16 2 = 5 by decide]
end PlanCost
