module
public import PlanCost.Quad
public import QuadStep.Funs
@[expose] public section
namespace QuadStep
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup RustCall FlatProtocol PlanCost
noncomputable section
set_option maxRecDepth 2048

def eval : Wiring Evaluation := ⟨apply_zero,apply_key,apply_fix,apply_copy⟩

def pass (b : Builder Evaluation) : RustCall.Builder Evaluation := ⟨b.sink,b.key,b.next⟩
def back (b : RustCall.Builder Evaluation) : Builder Evaluation := ⟨b.sink,b.key,b.next⟩

theorem call_eq (b : Builder Evaluation) (v : U64) (n : Idx) :
    b.call eval v n =
      (do let r ← RustCall.root RustCall.evaluation (pass b) v n
          ok (r.1,back r.2)) := by
  simp only [Builder.call,RustCall.root,RustCall.Builder.call,eval,RustCall.evaluation,
    pass,back,Std.bind_assoc,bind_ok]
  rfl

abbrev Buffer := Slice (Option Idx)

def read (xs : Nodes) (k : Nat) := xs[k]?.join

def Contains (nodes : Buffer) (i : Nat) (x : Option Nat) :=
  ∃ h : i < nodes.val.length, nodes.val[i].map (fun j => j.val) = x

def Ready (nodes : Buffer) (xs : Nodes) (lo : Nat) : Prop :=
  ∀ i, lo ≤ i → i < xs.length → Contains nodes i (read xs i)

def Valid (xs : Nodes) :=
  ∀ i v, read xs i = some v → v < 561

theorem set_val (nodes : Buffer) (j : Idx) (x : Option Idx) :
    (nodes.set j x).val = nodes.val.set j.val x := Slice.set_val_eq nodes j x

theorem unchanged (nodes : Buffer) (j : Idx) (x : Option Idx) (u : Option Nat)
    (i : Nat) (ne : i ≠ j.val) (h : Contains nodes i u) :
    Contains (nodes.set j x) i u := by
  obtain ⟨hi,hv⟩ := h
  have hv' : nodes.val[i]?.bind (fun z => some (z.map (fun k => k.val))) = some u := by
    rw [List.getElem?_eq_getElem hi]
    exact congrArg some hv
  have hi' : i < (nodes.set j x).val.length := by rw [set_val,List.length_set]; exact hi
  refine ⟨hi',?_⟩
  have eq : (nodes.set j x).val[i]? = nodes.val[i]? := by
    rw [set_val,List.getElem?_set,ite_eq_right (Ne.symm ne)]
  rw [← eq,List.getElem?_eq_getElem hi'] at hv'
  exact Option.some.inj hv'

theorem keep (nodes : Buffer) (j : Idx) (x : Option Idx) (xs : Nodes)
    (h : Ready nodes xs (4*j.val)) :
    Ready (nodes.set j x) xs (4*(j.val+1)) := by
  intro i lo hi
  exact unchanged nodes j x _ i (by omega) (h i (by omega) hi)

theorem push (nodes : Buffer) (j : Idx) (x : Idx) (ps : Nodes)
    (h : Ready nodes ps.reverse 0) (hj : j.val = ps.length)
    (hi : j.val < nodes.val.length) :
    Ready (nodes.set j (some x)) (some x.val :: ps).reverse 0 := by
  intro i _ bound
  simp only [List.length_reverse,List.length_cons] at bound
  simp only [List.reverse_cons,read,List.getElem?_append,List.length_reverse]
  split
  · exact unchanged nodes j _ _ _ (by omega) (h i (Nat.zero_le _) (by simpa))
  · have he : i = j.val := by omega
    subst i
    simp only [←hj,Nat.sub_self,List.getElem?_cons_zero,Option.join]
    unfold Contains
    rw [set_val]
    refine ⟨by rw [List.length_set];omega,?_⟩
    rw [List.getElem_set_self]
    rfl

theorem push_valid (x : Idx) (hx : x.val < 561) (ps : Nodes) (h : Valid ps.reverse) :
    Valid (some x.val :: ps).reverse := by
  intro i v hv
  simp only [List.reverse_cons,read,List.getElem?_append] at hv
  split at hv
  · exact h i v hv
  · by_cases eq : i = ps.length
    · subst i; simp at hv; omega
    · simp only [List.length_reverse] at *
      rw [List.getElem?_eq_none (by simp;omega)] at hv; contradiction
end
end QuadStep
