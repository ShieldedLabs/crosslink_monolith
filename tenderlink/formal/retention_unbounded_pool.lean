import Std

/-!
Generic physical-reference lemma for retention_pool.qnt. Values may be arbitrary
body/header/certificate records; neither the positions nor roles need be finite.
Expected contents are ghost snapshots, not an extra implementation allocation.
A saved image contains its own contents function, not aliases into the workspace.
No certificate admission, semantic validity, signature, or Rust refinement claim.
-/
namespace RetentionPool
open Classical

variable {Pos Role Content : Type}

structure Image (Pos Role Content : Type) where
  contents : Pos → Content
  refs : Role → Option (Pos × Content)
  intent : Option (Pos × Content)

def Coherent (i : Image Pos Role Content) : Prop :=
  (∀ r p c, i.refs r = some (p, c) → i.contents p = c) ∧
  (∀ p c, i.intent = some (p, c) → i.contents p = c)

def Free (i : Image Pos Role Content) (p : Pos) : Prop :=
  (∀ r c, i.refs r ≠ some (p, c)) ∧
  (∀ c, i.intent ≠ some (p, c))

noncomputable def write (i : Image Pos Role Content) (p : Pos) (c : Content) :=
  { i with contents := fun q => if q = p then c else i.contents q }

noncomputable def attach (i : Image Pos Role Content) (r : Role) (p : Pos) :=
  { i with refs := fun s => if s = r then some (p, i.contents p) else i.refs s }

noncomputable def drop (i : Image Pos Role Content) (r : Role) :=
  { i with refs := fun s => if s = r then none else i.refs s }

def reserve (i : Image Pos Role Content) (p : Pos) :=
  { i with intent := some (p, i.contents p) }

noncomputable def finish (i : Image Pos Role Content) (r : Role) :=
  { i with refs := fun s => if s = r then i.intent else i.refs s, intent := none }

theorem write_preserves (i : Image Pos Role Content) (p : Pos) (c : Content)
    (hi : Coherent i) (hf : Free i p) : Coherent (write i p c) := by
  classical
  constructor
  · intro r q d hr
    have hq : q ≠ p := by
      intro e
      subst q
      exact hf.1 r d hr
    simpa [write, hq] using hi.1 r q d hr
  · intro q d hr
    have hq : q ≠ p := by
      intro e
      subst q
      exact hf.2 d hr
    simpa [write, hq] using hi.2 q d hr

theorem attach_preserves (i : Image Pos Role Content) (r : Role) (p : Pos)
    (hi : Coherent i) : Coherent (attach i r p) := by
  classical
  constructor
  · intro s q c hs
    by_cases h : s = r
    · simp [attach, h] at hs
      rcases hs with ⟨rfl, rfl⟩
      rfl
    · exact hi.1 s q c (by simpa [attach, h] using hs)
  · exact hi.2

theorem drop_preserves (i : Image Pos Role Content) (r : Role)
    (hi : Coherent i) : Coherent (drop i r) := by
  classical
  constructor
  · intro s q c hs
    by_cases h : s = r
    · simp [drop, h] at hs
    · exact hi.1 s q c (by simpa [drop, h] using hs)
  · exact hi.2

theorem reserve_preserves (i : Image Pos Role Content) (p : Pos)
    (hi : Coherent i) : Coherent (reserve i p) := by
  constructor
  · exact hi.1
  · intro q c hs
    simp [reserve] at hs
    rcases hs with ⟨rfl, rfl⟩
    rfl

theorem finish_preserves (i : Image Pos Role Content) (r : Role)
    (hi : Coherent i) : Coherent (finish i r) := by
  classical
  constructor
  · intro s p c hs
    by_cases h : s = r
    · exact hi.2 p c (by simpa [finish, h] using hs)
    · exact hi.1 s p c (by simpa [finish, h] using hs)
  · simp [finish]

structure State (Pos Role Content : Type) where
  work : Image Pos Role Content
  saved : Image Pos Role Content

def Safe (s : State Pos Role Content) : Prop :=
  Coherent s.work ∧ Coherent s.saved

def initial (contents : Pos → Content) : State Pos Role Content :=
  let i := Image.mk contents (fun _ => none) none
  ⟨i, i⟩

-- Reserve/finish retain the source guards even though coherence itself permits
-- more schedules. Attach may alias an existing exact stored content.
inductive Step : State Pos Role Content → State Pos Role Content → Prop where
  | write (s) (p) (c) : Free s.work p →
      Step s { s with work := write s.work p c }
  | attach (s) (r) (p) : Step s { s with work := attach s.work r p }
  | drop (s) (r) : Step s { s with work := drop s.work r }
  | reserve (s) (p) : s.work.intent = none → Free s.work p →
      Step s { s with work := reserve s.work p }
  | finish (s) (r) (p) (c) : s.work.intent = some (p, c) →
      Step s { s with work := finish s.work r }
  | checkpoint (s) : Step s { s with saved := s.work }
  | crash (s) : Step s { s with work := s.saved }
  | stutter (s) : Step s s

theorem initial_safe (contents : Pos → Content) : Safe (initial (Role := Role) contents) := by
  simp [Safe, Coherent, initial]

theorem step_safe {s t : State Pos Role Content} (h : Step s t)
    (hs : Safe s) : Safe t := by
  cases h with
  | write p c hf => exact ⟨write_preserves _ _ _ hs.1 hf, hs.2⟩
  | attach r p => exact ⟨attach_preserves _ _ _ hs.1, hs.2⟩
  | drop r => exact ⟨drop_preserves _ _ hs.1, hs.2⟩
  | reserve p _ _ => exact ⟨reserve_preserves _ _ hs.1, hs.2⟩
  | finish r _ _ _ => exact ⟨finish_preserves _ _ hs.1, hs.2⟩
  | checkpoint => exact ⟨hs.1, hs.1⟩
  | crash => exact ⟨hs.2, hs.2⟩
  | stutter => exact hs

inductive Reachable (contents : Pos → Content) : State Pos Role Content → Prop where
  | init : Reachable contents (initial contents)
  | step {s t} : Reachable contents s → Step s t → Reachable contents t

theorem reachable_safe {contents : Pos → Content} {s : State Pos Role Content}
    (h : Reachable contents s) : Safe s := by
  induction h with
  | init => exact initial_safe _
  | step _ h ih => exact step_safe h ih

-- Explicit immutable-snapshot fact: later writes never change saved contents.
theorem write_saved (s : State Pos Role Content) (p : Pos) (c : Content) :
    ({ s with work := write s.work p c } : State Pos Role Content).saved = s.saved := rfl

-- Exact physical certificate capacity. This finite pigeonhole lemma places no
-- bound on content or history. Aliased roles only make more space available.
theorem four_slots_three_refs (a b c : Option (Fin 4)) :
    ∃ p : Fin 4, a ≠ some p ∧ b ≠ some p ∧ c ≠ some p := by
  classical
  apply Classical.byContradiction
  intro h
  have cover (p : Fin 4) : a = some p ∨ b = some p ∨ c = some p := by
    by_cases ha : a = some p
    · exact Or.inl ha
    by_cases hb : b = some p
    · exact Or.inr (Or.inl hb)
    by_cases hc : c = some p
    · exact Or.inr (Or.inr hc)
    exact False.elim (h ⟨p, ha, hb, hc⟩)
  rcases cover 0 with h0 | h0 | h0 <;>
    rcases cover 1 with h1 | h1 | h1 <;>
    rcases cover 2 with h2 | h2 | h2 <;>
    rcases cover 3 with h3 | h3 | h3 <;> simp_all

theorem certificate_spare (i : Image (Fin 4) (Fin 3) Content)
    (hi : i.intent = none) : ∃ p, Free i p := by
  obtain ⟨p, h0, h1, h2⟩ := four_slots_three_refs
    ((i.refs 0).map Prod.fst) ((i.refs 1).map Prod.fst) ((i.refs 2).map Prod.fst)
  refine ⟨p, ?_, ?_⟩
  · intro r c hr
    have he : (i.refs r).map Prod.fst = some p := by simp [hr]
    have r_cases : r = 0 ∨ r = 1 ∨ r = 2 := by omega
    rcases r_cases with rfl | rfl | rfl
    · exact h0 he
    · exact h1 he
    · exact h2 he
  · simp [hi]

-- Nonvacuity: reserve, checkpoint, overwrite another position, then crash.
-- Both an active alias and an unpublished intent survive in the saved image.
noncomputable def witness : State Nat Nat Nat :=
  let i := initial (fun _ => 0)
  let a := { i with work := attach (reserve (write i.work 0 7) 0) 1 0 }
  let b := { a with saved := a.work }
  let c := { b with work := write b.work 1 9 }
  { c with work := c.saved }

theorem witness_reachable : Reachable (fun _ : Nat => 0) witness := by
  classical
  let i : State Nat Nat Nat := initial (fun _ => 0)
  let w := { i with work := write i.work 0 7 }
  let r := { w with work := reserve w.work 0 }
  let a := { r with work := attach r.work 1 0 }
  let b := { a with saved := a.work }
  let c := { b with work := write b.work 1 9 }
  have hw : Reachable (fun _ => 0) w :=
    .step .init (.write i 0 7 (by simp [i, Free, initial]))
  have hr : Reachable (fun _ => 0) r :=
    .step hw (.reserve w 0 rfl (by simp [w, i, Free, write, initial]))
  have ha := Reachable.step hr (Step.attach r 1 0)
  have hb := Reachable.step ha (Step.checkpoint a)
  have hc := Reachable.step hb (Step.write b 1 9 (by
    simp [b, a, r, w, i, Free, attach, reserve, write, initial]))
  exact Reachable.step hc (Step.crash c)

theorem witness_contents : witness.work.contents 0 = 7 ∧
    witness.work.refs 1 = some (0, 7) ∧ witness.work.intent = some (0, 7) ∧
    witness.work.contents 1 = 0 := by
  classical
  simp [witness, attach, reserve, write, initial]

#print axioms reachable_safe
#print axioms write_preserves
#print axioms certificate_spare
#print axioms write_saved
#print axioms witness_reachable
#print axioms witness_contents
end RetentionPool
