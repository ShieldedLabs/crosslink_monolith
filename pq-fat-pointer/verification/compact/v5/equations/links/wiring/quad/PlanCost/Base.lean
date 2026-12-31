module
public import PathStep.Path
@[expose] public section
namespace PlanCost
open FlatProtocol FlatProtocol.Algebra FlatSpec

theorem bind {A B : Type} (x : Build A) (f : A → Build B) (p : Plan) :
    ((x >>= f).run p) = (f (x.run p).1).run (x.run p).2 := by
  rw [StateT.run_bind]; rfl

theorem ret {A : Type} (a : A) (p : Plan) :
    ((pure a : Build A).run p) = (a,p) := rfl

theorem loop {A B : Type} (f : A → B → Build (ForInStep B))
    (measure : B → Nat) (cost change : A → Nat)
    (step : ∀ a b p, ∃ t,
        ((f a b).run p).1 = .yield t ∧ measure t = measure b + change a ∧
        ((f a b).run p).2.count = p.count + cost a)
    (as' : List A) (b : B) (p : Plan) :
    let q := (forIn as' b f).run p
    measure q.1 = measure b + (as'.map change).sum ∧
    q.2.count = p.count + (as'.map cost).sum := by
  induction as' generalizing b p with
  | nil => rw [List.forIn_nil,ret]; simp
  | cons a as' ih =>
    obtain ⟨t,yt,mt,ct⟩ := step a b p
    rw [List.forIn_cons,bind,yt]
    simpa only [List.map_cons,List.sum_cons,←Nat.add_assoc,mt,ct] using
      (show measure ((forIn as' t f).run ((f a b).run p).2).1 =
          measure b + change a + (as'.map change).sum ∧
        ((forIn as' t f).run ((f a b).run p).2).2.count =
          p.count + cost a + (as'.map cost).sum from by
            have hi := ih t ((f a b).run p).2
            dsimp only at hi
            rw [mt,ct] at hi
            exact hi)

theorem stable {A B : Type} (f : A → B → Build (ForInStep B))
    (step : ∀ a b p, ∃ t, ((f a b).run p).1 = .yield t ∧ ((f a b).run p).2.count = p.count)
    (as' : List A) (b : B) (p : Plan) :
    ((forIn as' b f).run p).2.count = p.count := by
  have h := loop f (fun _ => 0) (fun _ => 0) (fun _ => 0) (by
    intro a b p
    obtain ⟨t,ht,ct⟩ := step a b p
    exact ⟨t,ht,rfl,ct⟩) as' b p
  simpa using h.2

theorem assigned (i j : Nat) (s : Source) (p : Plan) :
    ((assign i j s).run p).2.count = p.count := rfl

theorem copied (i j n src : Nat) (p : Plan) :
    ((copy i j n src).run p).2.count = p.count := by
  simp only [copy,Std.Legacy.Range.forIn_eq_forIn_range',bind,ret]
  apply stable
  intro a b s
  exact ⟨_,rfl,rfl⟩

theorem fixed (i j n : Nat) (key : Bytes) (p : Plan) :
    ((Algebra.fix i j n key).run p).2.count = p.count := by
  simp only [Algebra.fix,Std.Legacy.Range.forIn_eq_forIn_range',bind,ret]
  apply stable
  intro a b s
  exact ⟨_,rfl,rfl⟩

theorem called (key : Bytes) (addr len : Nat) (h : len ≤ 64) (p : Plan) :
    ((call key addr len).run p).2.count = p.count+1 := by
  cases p
  rw [←RustCall.callWith_eq,RustCall.call_model _ _ _ _ _ _ (by omega) (by omega)]

theorem climb (key : Bytes) (prev index base shift h n : Nat) (p : Plan) :
    ((PathStep.remaining key prev index base shift h n).run p).2.count = p.count+n := by
  induction n generalizing prev h p with
  | zero => simp [PathStep.remaining]; rfl
  | succ n ih =>
    rw [PathStep.remaining_cons]
    simp only [ih,PathStep.layer,bind,ret,copied,called _ _ _ (by decide : 32 ≤ 64)]
    omega

theorem climbed (key : Bytes) (prev index base shift n : Nat) (p : Plan) :
    ((path key prev index base shift n).run p).2.count = p.count+n := by
  rw [PathStep.path_eq,climb]
end PlanCost
