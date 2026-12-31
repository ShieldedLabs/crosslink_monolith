module
public import FullQuorum
public import Mathlib.Data.Fintype.EquivFin

/-! The parent sorts private addresses using Boolean switches and uses the
    reverse sequence on their authenticated lane values. Occurrences are
    indexed throughout, so repeated addresses retain their coefficients. -/
@[expose] public section
namespace Compact.Full.Switch

open Compact.Full.Quorum (bit)

structure Step (n : Nat) where
  a : Fin n
  b : Fin n
  move : Bool

variable {n : Nat}

def permutation (s : Step n) : Equiv.Perm (Fin n) :=
  if s.move then Equiv.swap s.a s.b else Equiv.refl _

def apply {A : Type} (s : Step n) (v : Fin n → A) : Fin n → A :=
  fun i => v (permutation s i)

@[simp] theorem twice {A : Type} (s : Step n) (v : Fin n → A) :
    apply s (apply s v) = v := by
  funext i
  simp [apply,permutation]
  split <;> simp_all

/-- On every wire, the XOR-and-multiply implementation is the same
    conditional swap, including arbitrary extension-field lane values. -/
theorem field_gate {F : Type} [Field F] [CharP F 2] (s : Step n)
    (v : Fin n → F) (distinct : s.a ≠ s.b) :
    let delta := bit s.move * (v s.a + v s.b)
    apply s v s.a = v s.a + delta ∧ apply s v s.b = v s.b + delta ∧
      ∀ i, i ≠ s.a → i ≠ s.b → apply s v i = v i := by
  have cancels (z : F) : z+z = 0 := by
    have h : (1:F)+1 = 0 := by
      calc
        (1:F)+1 = (2 : Nat) := by norm_num
        _ = 0 := (CharP.cast_eq_zero_iff F 2 2).mpr (dvd_refl 2)
    calc
      z+z = z*((1:F)+1) := by ring
      _ = 0 := by simp [h]
  intro delta
  change apply s v s.a = v s.a + bit s.move * (v s.a + v s.b) ∧
    apply s v s.b = v s.b + bit s.move * (v s.a + v s.b) ∧ _
  cases move : s.move
  · simp [apply,permutation,move,bit]
  · simp only [apply,permutation,move,ite_true,Equiv.swap_apply_left,Equiv.swap_apply_right,
      bit,one_mul]
    refine ⟨?_,?_,?_⟩
    · rw [← add_assoc,cancels,zero_add]
    · rw [add_comm (v s.a) (v s.b),← add_assoc,cancels,zero_add]
    · intro i a b
      rw [Equiv.swap_apply_of_ne_of_ne a b]

def run {A : Type} (steps : List (Step n)) (v : Fin n → A) :=
  steps.foldl (fun v s => apply s v) v

theorem append {A : Type} (l r : List (Step n)) (v : Fin n → A) :
    run (l++r) v = run r (run l v) := by simp [run,List.foldl_append]

theorem restore {A : Type} (steps : List (Step n)) (v : Fin n → A) :
    run steps.reverse (run steps v) = v := by
  induction steps generalizing v with
  | nil => rfl
  | cons s rest ih =>
    simp only [List.reverse_cons,append]
    change apply s (run rest.reverse (run rest (apply s v))) = v
    rw [ih,twice]

def route (steps : List (Step n)) : Equiv.Perm (Fin n) :=
  steps.foldl (fun p s => (permutation s).trans p) (Equiv.refl _)

theorem route_apply (steps : List (Step n)) {A : Type} (v : Fin n → A) :
    run steps v = fun i => v (route steps i) := by
  suffices ∀ (p : Equiv.Perm (Fin n)),
    run steps (fun i => v (p i)) = fun i =>
      v ((steps.foldl (fun p s => (permutation s).trans p) p) i) by
    exact this (Equiv.refl _)
  induction steps with
  | nil => intro p; rfl
  | cons s rest ih =>
    intro p
    exact ih ((permutation s).trans p)

variable {m : Nat}

/-- Ranged retained slots cannot be filled by the sentinel. Since their
    count equals the number of real input occurrences, each occurrence
    appears once even if several carry the same address. -/
theorem retained (room : m ≤ n) (route : Equiv.Perm (Fin n))
    (addresses : Fin m → Nat) (sentinel : Nat)
    (ranged : ∀ i : Fin m,
      (if h : (route (Fin.castLE room i)).val < m then
        addresses ⟨(route (Fin.castLE room i)).val,h⟩
      else sentinel) < sentinel) :
    ∃ p : Equiv.Perm (Fin m), ∀ i, Fin.castLE room (p i) = route (Fin.castLE room i) := by
  have inside (i : Fin m) : (route (Fin.castLE room i)).val < m := by
    by_contra! no
    have h := ranged i
    rw [dite_eq_right (by omega)] at h
    exact (Nat.lt_irrefl _ h)
  let f (i : Fin m) : Fin m := ⟨(route (Fin.castLE room i)).val,inside i⟩
  have injective : Function.Injective f := by
    intro i j h
    apply Fin.ext
    have same := congrArg Fin.val h
    have q : route (Fin.castLE room i) = route (Fin.castLE room j) := Fin.ext same
    exact congrArg (fun x : Fin n => x.val) (route.injective q)
  let p := Equiv.ofBijective f ⟨injective,Finite.injective_iff_surjective.mp injective⟩
  exact ⟨p,fun i => rfl⟩

end Compact.Full.Switch
