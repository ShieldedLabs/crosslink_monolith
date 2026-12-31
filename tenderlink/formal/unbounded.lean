import Std
import Lean.Elab.Tactic.Omega

/-!
Unbounded fixed-height safety of an authenticated, monotone-round tenderlink kernel.
This file uses Lean's kernel and core libraries, not an SMT oracle or mathlib.
See UNBOUNDED.md for the exact abstraction/refinement boundary.
-/

namespace Tenderlink
noncomputable section

universe u v
variable {Node : Type u} {Value : Type v}

/-- A finite weighted roster. Repeated list entries can be collapsed by summing
    their weights; the proof does not require a fixed cardinality. -/
def mass (ns : List Node) (w : Node → Nat) (P : Node → Prop) : Nat := by
  classical
  exact ns.foldr (fun n s => (if P n then w n else 0) + s) 0

private theorem mass_mono (ns : List Node) (w : Node → Nat)
    (P Q : Node → Prop) (h : ∀ n ∈ ns, P n → Q n) :
    mass ns w P ≤ mass ns w Q := by
  classical
  induction ns with
  | nil => simp [mass]
  | cons n ns ih =>
    have hn := h n (by simp)
    have ht := ih (fun k hk => h k (by simp [hk]))
    simp only [mass, List.foldr_cons] at *
    by_cases hp : P n <;> by_cases hq : Q n <;> simp [hp, hq] at * <;> omega

private theorem mass_pair_le (ns : List Node) (w : Node → Nat)
    (P Q F : Node → Prop) (h : ∀ n ∈ ns, P n → Q n → F n) :
    mass ns w P + mass ns w Q ≤ mass ns w (fun _ => True) + mass ns w F := by
  classical
  induction ns with
  | nil => simp [mass]
  | cons n ns ih =>
    have hn := h n (by simp)
    have ht := ih (fun k hk => h k (by simp [hk]))
    simp only [mass, List.foldr_cons] at *
    by_cases hp : P n <;> by_cases hq : Q n <;> by_cases hf : F n <;>
      simp [hp, hq, hf] at * <;> omega

private theorem mass_split (ns : List Node) (w : Node → Nat)
    (P F : Node → Prop) :
    mass ns w P = mass ns w (fun n => P n ∧ ¬ F n) + mass ns w (fun n => P n ∧ F n) := by
  classical
  induction ns with
  | nil => simp [mass]
  | cons n ns ih =>
    simp only [mass, List.foldr_cons] at *
    by_cases hp : P n <;> by_cases hf : F n <;> simp [hp, hf] at * <;> omega

private theorem mass_zero (ns : List Node) (w : Node → Nat)
    (P : Node → Prop) (h : ∀ n ∈ ns, ¬ P n) : mass ns w P = 0 := by
  classical
  induction ns with
  | nil => simp [mass]
  | cons n ns ih =>
    have hn := h n (by simp)
    have ht := ih (fun k hk => h k (by simp [hk]))
    simp [mass, hn] at *
    exact ht

structure Network (Node : Type u) where
  roster : List Node
  weight : Node → Nat
  faulty : Node → Prop
  faultBound : 3 * mass roster weight faulty ≤ mass roster weight (fun _ => True)

namespace Network
variable (C : Network Node)

def correct (n : Node) : Prop := n ∈ C.roster ∧ ¬ C.faulty n
def total : Nat := mass C.roster C.weight (fun _ => True)
def quorum (P : Node → Prop) : Prop := 2 * C.total < 3 * mass C.roster C.weight P
def witness (P : Node → Prop) : Prop := C.total < 3 * mass C.roster C.weight P

/-- WA1: two strict weighted quorums have a correct common signer.
    A non-strict one-third fault bound suffices for safety. -/
theorem quorum_intersection {P Q : Node → Prop} (hp : C.quorum P) (hq : C.quorum Q) :
    ∃ n, C.correct n ∧ P n ∧ Q n := by
  classical
  apply Classical.byContradiction
  intro hn
  have h : ∀ n ∈ C.roster, P n → Q n → C.faulty n := by
    intro n hm hpn hqn
    apply Classical.byContradiction
    intro hf
    exact hn ⟨n, ⟨hm, hf⟩, hpn, hqn⟩
  have hs := mass_pair_le C.roster C.weight P Q C.faulty h
  have hf := C.faultBound
  unfold quorum total at hp hq
  omega

/-- WA2: the correct part of a quorum has strictly more than one third weight. -/
theorem quorum_correct_weight {P : Node → Prop} (hp : C.quorum P) :
    C.witness (fun n => P n ∧ ¬ C.faulty n) := by
  have hs := mass_split C.roster C.weight P C.faulty
  have hf := mass_mono C.roster C.weight (fun n => P n ∧ C.faulty n)
    C.faulty (fun _ _ hn => hn.2)
  have hb := C.faultBound
  unfold quorum total at hp
  unfold witness total
  omega

/-- WA3: a strict one-third witness contains a correct signer. -/
theorem witness_correct {P : Node → Prop} (hp : C.witness P) :
    ∃ n, C.correct n ∧ P n := by
  classical
  apply Classical.byContradiction
  intro hn
  have h : ∀ n ∈ C.roster, P n → C.faulty n := by
    intro n hm hpn
    apply Classical.byContradiction
    intro hf
    exact hn ⟨n, ⟨hm, hf⟩, hpn⟩
  have hs := mass_mono C.roster C.weight P C.faulty h
  have hb := C.faultBound
  unfold witness total at hp
  omega

/-- WA4 needs the STRICT fault bound; it is not used in agreement. -/
theorem correct_quorum (strict : 3 * mass C.roster C.weight C.faulty < C.total) :
    C.quorum (fun n => ¬ C.faulty n) := by
  have hs := mass_split C.roster C.weight (fun _ => True) C.faulty
  simp only [true_and] at hs
  change C.total = mass C.roster C.weight (fun n => ¬ C.faulty n) +
    mass C.roster C.weight C.faulty at hs
  unfold quorum
  omega

/-- WA5: a quorum and a strict one-third witness intersect (not necessarily honestly). -/
theorem quorum_witness_intersection {P Q : Node → Prop}
    (hp : C.quorum P) (hq : C.witness Q) : ∃ n ∈ C.roster, P n ∧ Q n := by
  classical
  apply Classical.byContradiction
  intro hn
  have h : ∀ n ∈ C.roster, P n → Q n → False := by
    intro n hm hpn hqn
    exact hn ⟨n, hm, hpn, hqn⟩
  have hs := mass_pair_le C.roster C.weight P Q (fun _ => False) h
  have hz := mass_zero C.roster C.weight (fun _ => False) (by simp)
  unfold quorum total at hp
  unfold witness total at hq
  omega

theorem quorum_correct {P : Node → Prop} (hp : C.quorum P) :
    ∃ n, C.correct n ∧ P n := by
  obtain ⟨n, hc, hp, _⟩ := C.quorum_intersection hp hp
  exact ⟨n, hc, hp⟩

/-- Adding genuine signatures cannot invalidate a weighted certificate. -/
theorem quorum_mono {P Q : Node → Prop} (h : ∀ n, P n → Q n)
    (hp : C.quorum P) : C.quorum Q := by
  have hm := mass_mono C.roster C.weight P Q (fun n _ => h n)
  unfold quorum at *
  omega
end Network

/-- A more general integer-threshold rule. Its premise is an arithmetic
    inequality over weights, not an axiom of certificate intersection. -/
structure ThresholdNetwork (Node : Type u) where
  roster : List Node
  weight : Node → Nat
  faulty : Node → Prop
  minimum : Nat
  overlapBound : mass roster weight (fun _ => True) + mass roster weight faulty < 2 * minimum

namespace ThresholdNetwork
variable (C : ThresholdNetwork Node)

def correct (n : Node) : Prop := n ∈ C.roster ∧ ¬ C.faulty n
def quorum (P : Node → Prop) : Prop := C.minimum ≤ mass C.roster C.weight P

theorem quorum_intersection {P Q : Node → Prop} (hp : C.quorum P) (hq : C.quorum Q) :
    ∃ n, C.correct n ∧ P n ∧ Q n := by
  classical
  apply Classical.byContradiction
  intro hn
  have h : ∀ n ∈ C.roster, P n → Q n → C.faulty n := by
    intro n hm hpn hqn
    apply Classical.byContradiction
    intro hf
    exact hn ⟨n, ⟨hm, hf⟩, hpn, hqn⟩
  have hs := mass_pair_le C.roster C.weight P Q C.faulty h
  have hb := C.overlapBound
  unfold quorum at hp hq
  omega

theorem quorum_mono {P Q : Node → Prop} (h : ∀ n, P n → Q n)
    (hp : C.quorum P) : C.quorum Q :=
  Nat.le_trans hp (mass_mono C.roster C.weight P Q (fun n _ => h n))

/-- Tenderlink's strict integer quorum is exactly floor(2W/3)+1. -/
theorem strict_iff_minimum (total signed : Nat) :
    2 * total < 3 * signed ↔ (2 * total) / 3 + 1 ≤ signed := by
  omega

/-- The sharp uniform sufficient fault condition may exceed one third when
    integer rounding creates extra overlap. Subtraction is avoided here. -/
theorem nonstrict_third_implies_overlap (total faulty : Nat) (h : 3 * faulty ≤ total) :
    total + faulty < 2 * ((2 * total) / 3 + 1) := by
  omega
end ThresholdNetwork

end
end Tenderlink
