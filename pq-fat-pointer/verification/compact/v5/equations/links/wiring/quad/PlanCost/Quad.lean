module
public import PlanCost.Base
@[expose] public section
namespace PlanCost
open FlatProtocol FlatProtocol.Algebra FlatSpec

abbrev Nodes := List (Option Nat)

def childrenLoop (children : Nodes) (i j k : Nat) (_u : PUnit) : Build (ForInStep PUnit) := do
  match children[4*j+k]?.join with
  | some prev =>
    copy i (4+2*k) 2 prev
    return .yield PUnit.unit
  | _ => return .yield PUnit.unit

theorem children_stable (children : Nodes) (i j : Nat) (p : Plan) :
    ((forIn [:4] PUnit.unit (childrenLoop children i j)).run p).2.count = p.count := by
  rw [Std.Legacy.Range.forIn_eq_forIn_range']
  apply stable
  intro a b s
  unfold childrenLoop
  split <;> simp only [bind,ret,copied] <;> simp

def parent (key : Bytes) (base shift level : Nat) (children : Nodes)
    (j : Nat) (parents : Nodes) : Build (ForInStep Nodes) := do
  let i ← call key (base + level*2^shift + j) 64
  forIn [:4] PUnit.unit (childrenLoop children i j)
  return .yield (some i :: parents)

def level (key : Bytes) (base shift l : Nat) (children : Nodes) : Build (ForInStep Nodes) := do
  let ps ← forIn [:children.length/4] [] (parent key base shift l children)
  return .yield ps.reverse

theorem level_count (key : Bytes) (base shift l : Nat) (children : Nodes) (p : Plan) :
    ∃ ps, ((level key base shift l children).run p).1 = .yield ps ∧
      ps.length = children.length/4 ∧
      ((level key base shift l children).run p).2.count = p.count+children.length/4 := by
  have h := loop (parent key base shift l children) List.length (fun _ => 1) (fun _ => 1)
    (by
      intro a b s
      simp only [parent,bind,ret,children_stable,called _ _ _ (by decide : 64 ≤ 64)]
      exact ⟨_,rfl,rfl,trivial⟩) (List.range' 0 (children.length/4)) [] p
  dsimp only at h
  simp only [level,bind,ret,Std.Legacy.Range.forIn_eq_forIn_range',Std.Legacy.Range.size]
  refine ⟨_,rfl,?_⟩
  simpa using h

def cost (n : Nat) : Nat → Nat
  | 0 => 0
  | d+1 => n/4 + cost (n/4) d

theorem levels (key : Bytes) (base shift : Nat) (ls : List Nat) (children : Nodes) (p : Plan) :
    ((forIn ls children (level key base shift)).run p).2.count = p.count+cost children.length ls.length := by
  induction ls generalizing children p with
  | nil => rw [List.forIn_nil,ret]; rfl
  | cons l ls ih =>
    obtain ⟨ps,hp,hl,hq⟩ := level_count key base shift l children p
    rw [List.forIn_cons,bind,hp]
    simp only [ih,hl,hq,List.length_cons,cost,Nat.add_assoc]

theorem quad_eq (key : Bytes) (children : Nodes) (base shift depth : Nat) :
    quad key children base shift depth =
      (do let ps ← forIn [:depth] children (level key base shift)
          return ps.head?.join.getD 0) := by

  rfl

theorem quad_count (key : Bytes) (children : Nodes) (base shift depth : Nat) (p : Plan) :
    ((quad key children base shift depth).run p).2.count =
      p.count + cost children.length depth := by
  rw [quad_eq,bind,ret]
  simp [Std.Legacy.Range.forIn_eq_forIn_range',Std.Legacy.Range.size,levels]
end PlanCost
