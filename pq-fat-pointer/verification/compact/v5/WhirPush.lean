module
public import WhirClaims

/-! A delayed callback has a valid range when appended, independent of
    any eventual terminal point. Its meaning is proved at all such points,
    not just those where one of the equations succeeds. -/
@[expose] public section
namespace Compact.Portable.WhirGlue
open Aeneas Aeneas.Std Result WP RustPilot alloc.vec ScalarBridge
open FlatProtocol FlatProtocol.Algebra WhirBatch WhirHost WhirArithmetic WhirReads
set_option maxHeartbeats 1400000
set_option maxRecDepth 2100
noncomputable section

variable {n : Nat} {s : State} {p : WhirFlow.Input}
  {pt : Point} {ds : List Pending} {es : List Event}

def Ready (p : WhirFlow.Input) (n : Nat) (s : State) (pt : Point)
    (ds : List Pending) (es : List Event) :=
  At (WhirFlow.image p (kept n)) p.first s pt ds es

theorem push (now : Ready p n s pt ds es) (space : ds.length < 12)
    (c : Claim) (valid : c.valid n) :
    ∃ u, append s c = ok u ∧ Ready p n u pt (ds ++ [c.pending]) es := by
  obtain ⟨u,call,h,tape,folds⟩ := append_ok (s := s) now.ready.2.1 space c valid
  have next : WhirFlow.Progress p u.tape es := tape.symm ▸ now.ready.2.2
  exact ⟨u,call,⟨⟨folds ▸ now.ready.1,h,next⟩,next.seen⟩⟩

theorem restore (xs : Point) (good : ValidPoint n xs) :
    (xs.map ofScalar).map scalar = xs := by
  rw [List.map_map]
  have eq : xs.map (scalar ∘ ofScalar) = xs.map id :=
    List.map_congr_left (fun x hx => scalar_ofScalar _ (good.2 _ hx))
  simpa only [List.map_id] using eq

theorem pushOOD (now : Ready p n s pt ds es) (space : ds.length < 12)
    (t : E) (start : Usize) (z : VectorE)
    (offset : start.val = pt.length) (size : pt.length + (point z).length = n) :
    ∃ weight u, append s ⟨t,start,.Ood z⟩ = ok u ∧
      (∀ xs, ValidPoint n xs → scalar (weight xs) = Algebra.eq (point z) (xs.drop start.val)) ∧
      Ready p n u pt (ds ++ [(t,weight)]) es := by
  let c : Claim := ⟨t,start,.Ood z⟩
  have valid : c.valid n := ⟨by simpa [c,Body.width,offset,point] using size,trivial⟩
  obtain ⟨u,call,next⟩ := push now space c valid
  refine ⟨c.value,u,call,?_,next⟩
  intro xs good
  simp only [Claim.value,Claim.evaluate,c,Body.apply,eq_correct,List.map_drop,restore xs good]
  rfl

theorem pushQueries (now : Ready p n s pt ds es) (space : ds.length < 12)
    (small : n ≤ 30) (t : E) (start mu : Usize) (qs : Indices) (ws : VectorE)
    (q : Query) (v : FlatProtocol.Level) (offset : start.val = pt.length)
    (size : pt.length + mu.val = n) (rem : mu.val = v.remaining)
    (indices : WhirBatch.indices qs = q.indices) (weights : Powers ws q) :
    ∃ weight u, append s ⟨t,start,.Queries mu qs ws⟩ = ok u ∧
      (∀ xs, ValidPoint n xs → scalar (weight xs) =
        poly (q.indices.map (column (normalizers v.remaining) · (xs.drop start.val))) q.mix) ∧
      Ready p n u pt (ds ++ [(t,weight)]) es := by
  let c : Claim := ⟨t,start,.Queries mu qs ws⟩
  have valid : c.valid n := by
    refine ⟨by rw [show c.start.val = pt.length from offset]; exact size,by
      change mu.val < 64 ∧ qs.val.length = ws.val.length
      obtain ⟨x,_,eq⟩ := weights
      exact ⟨by omega,by simp [eq,WhirPowers.length,←indices,WhirBatch.indices]⟩⟩
  obtain ⟨u,call,next⟩ := push now space c valid
  refine ⟨c.value,u,call,?_,next⟩
  intro xs good
  have len : ((xs.map ofScalar).drop start.val).length = mu.val := by
    rw [List.length_drop,List.length_map,good.1]
    omega
  have matchWeight := induced_eq mu.val (by omega) qs ws q indices weights _ len
  rw [List.map_drop,restore xs good] at matchWeight
  rw [←rem]
  exact matchWeight

end
end Compact.Portable.WhirGlue
