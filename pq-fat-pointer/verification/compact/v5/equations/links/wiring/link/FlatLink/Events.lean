module
public import FlatLink.Table
@[expose] public section
namespace FlatLink
open FlatProtocol FlatProtocol.Algebra

theorem read_congr {α β : Type} (x : Read α) (f g : α → Read β)
    (h : ∀ y es rest, x.run es = some (y,rest) → f y = g y) :
    x >>= f = x >>= g := by
  apply StateT.ext
  intro es
  rw [StateT.run_bind, StateT.run_bind]
  cases e : x.run es with
  | none => rfl
  | some y =>
    obtain ⟨a,rest⟩ := y
    simp [h a es rest e]

theorem read_map_length {α β : Type} (xs : List α) (f : α → Read β)
    (ys : List β) (es rest : List Event) (h : (xs.mapM f).run es = some (ys,rest)) :
    ys.length = xs.length := by
  induction xs generalizing es ys with
  | nil =>
    simp [List.mapM_nil, StateT.run_pure] at h
    simp [← h.1]
  | cons x xs ih =>
    rw [List.mapM_cons, StateT.run_bind] at h
    obtain ⟨⟨a,s⟩,ha,h⟩ := Option.bind_eq_some_iff.mp h
    rw [StateT.run_bind] at h
    obtain ⟨⟨tail,ts⟩,ht,h⟩ := Option.bind_eq_some_iff.mp h
    simp [StateT.run_pure] at h
    obtain ⟨rfl,rfl⟩ := h
    simpa only [List.length_cons,Nat.succ.injEq] using ih tail s ht

theorem many_length (n : Nat) (a : Read Scalar) (xs : Point) (es rest : List Event)
    (h : (many n a).run es = some (xs,rest)) : xs.length = n := by
  simpa using read_map_length (List.range n) (fun _ => a) xs es rest h

theorem layer_length (n : Nat) (rs : List Round) (es rest : List Event)
    (h : (layer n).run es = some (rs,rest)) : rs.length = n := by
  unfold layer at h
  have ht := read_map_length _ _ _ _ _ h
  simpa using ht

theorem layer_formula (rs : List Round) (s : Scalar) :
    rs.foldl (fun z r => r.a ^^^ mul r.t (z ^^^ r.c ^^^ mul r.t r.c)) s = fold rs s := by
  unfold fold
  have h (z : Nat) (r : Round) : poly [r.a,z ^^^ r.c,r.c] r.t =
      (r.a ^^^ mul r.t (z ^^^ r.c ^^^ mul r.t r.c)) := by
    simp only [poly,List.foldr_cons,List.foldr_nil,mul_zero_raw,Nat.xor_zero]
  simp only [h]

def Fits (g : Shape) : Prop :=
  g.blockLog ≤ g.logCalls ∧ g.groups ≤ 2^(g.logCalls-g.blockLog)
instance (g : Shape) : Decidable (Fits g) := by unfold Fits; infer_instance

set_option maxRecDepth 8192 in
set_option maxHeartbeats 2000000 in
theorem supported (k : Nat) (hk : k ≤ 1024) : Fits (shape k) := by
  have h : ∀ j : Fin 1025, Fits (shape j.val) := by decide +kernel
  exact h ⟨k,by omega⟩

end FlatLink
