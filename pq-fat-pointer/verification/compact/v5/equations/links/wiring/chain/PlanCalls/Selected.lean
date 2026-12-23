module
public import PlanCalls.Counts
@[expose] public section
namespace PlanCost
open FlatProtocol FlatProtocol.Algebra FlatSpec RustEval.Lookup
noncomputable section

theorem selected_count (s : Statement) (r : Roster s) (hints : Bytes)
    (p : Plan × Nat) (hp : p ∈ selected s r hints) : p.1.count = 561 := by
  obtain ⟨a,_,rfl⟩ := List.mem_map.mp hp
  simp only [signature_count]

def content (p : Plan × Nat) : List Assignment × Nat := (p.1.rules,p.2)
def restore (p : List Assignment × Nat) : Plan × Nat := (⟨561,p.1⟩,p.2)

theorem exact_plans (s : Statement) (r : Roster s) (hints : Bytes) (ps : List Piece) :
    selected s r hints = ps.map plan ↔
      (selected s r hints).map content = (ps.map plan).map content := by
  constructor
  · exact congrArg (List.map content)
  intro hc
  have lhs : ((selected s r hints).map content).map restore = selected s r hints := by
    rw [List.map_map]
    refine (List.map_congr_left (f := restore ∘ content) (g := id) (l := selected s r hints) ?_).trans (by simp)
    · intro p hp
      obtain ⟨⟨n,rules⟩,i⟩ := p
      have h : n = 561 := selected_count s r hints _ hp
      subst n
      rfl
  have rhs : ((ps.map plan).map content).map restore = ps.map plan := by
    rw [List.map_map,List.map_map]
    rfl
  exact lhs.symm.trans ((congrArg (List.map restore) hc).trans rhs)
end
end PlanCost
