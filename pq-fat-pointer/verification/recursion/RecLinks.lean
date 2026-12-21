module

public import RecBatching

/-!
# The ordered WHIR equations fed to the common link check

The error vector is built directly from the same witness rows as the
tree circuit. One entry per nonfinal batch, one per final occurrence.
The physical wire schedule and its refinement are explicit inputs.
-/

@[expose] public section
namespace RecursiveV3.Links
open FatPointer.Wiring Circuit Capacity

variable {K : Type} [Field K] {n : Nat}

def differences (b : Basis K) (j : Obligation K) (w : Witness) : List K :=
  match j with
  | .batch q l v => [accumulated b q w (powers q l) - v]
  | .finalRows q expected =>
    List.ofFn fun i => projection b q (w.rows (q.positions.get i)) - expected i

def errors (b : Basis K) (jobs : List (Obligation K)) (ws : List Witness) : List K :=
  (jobs.zipWith (differences b) ws).flatten

def Auth (j : Obligation K) (w : Witness) := Gates (query j) w

theorem entries (b : Basis K) (j : Obligation K) (w : Witness) :
    (differences b j w).length = Segments.terms j := by
  cases j <;> simp [differences, Segments.terms]

theorem length (b : Basis K) (jobs : List (Obligation K)) (ws : List Witness)
    (aligned : jobs.length = ws.length) :
    (errors b jobs ws).length = (jobs.map Segments.terms).sum := by
  induction jobs generalizing ws with
  | nil => cases ws <;> simp_all [errors]
  | cons j js ih =>
    cases ws with
    | nil => simp at aligned
    | cons w ws =>
      change (differences b j w ++ errors b js ws).length = _
      rw [List.length_append, entries, ih _ (Nat.succ.inj aligned)]
      rfl

theorem each (b : Basis K) (j : Obligation K) (w : Witness) :
    Enforce b j w ↔ Auth j w ∧ ∀ x ∈ differences b j w, x = 0 := by
  cases j with
  | batch q l v => simp [Enforce, Auth, query, differences, sub_eq_zero]
  | finalRows q e =>
    simp [Enforce, Auth, query, differences, individual, List.mem_ofFn, sub_eq_zero]

theorem all (b : Basis K) (jobs : List (Obligation K)) (ws : List Witness) :
    List.Forall₂ (Enforce b) jobs ws ↔
    List.Forall₂ Auth jobs ws ∧ ∀ x ∈ errors b jobs ws, x = 0 := by
  induction jobs generalizing ws with
  | nil => cases ws <;> simp [errors]
  | cons j js ih =>
    cases ws with
    | nil => simp
    | cons w ws =>
      have eq : errors b (j::js) (w::ws) = differences b j w ++ errors b js ws := rfl
      rw [List.forall₂_cons, List.forall₂_cons, each, ih, eq, List.forall_mem_append]
      tauto

/-- Passing the separate fixed and copy checks must imply all hash
and shape requirements for the selected rows. Instantiating this
implication for the physical packed trace remains a distinct obligation. -/
def Represents (trace : Fin n → Col → K) (xs : List (Wire K n))
    (jobs : List (Obligation K)) (ws : List Witness) : Prop :=
  jobs.length = ws.length ∧ Distinct xs ∧
  (Satisfies xs trace → List.Forall₂ Auth jobs ws)

theorem exact_checks (b : Basis K) {jobs : List (Obligation K)} {ws : List Witness}
    {trace : Fin n → Col → K} {xs : List (Wire K n)}
    (layout : Represents trace xs jobs ws)
    (ok : Batching.Correct trace xs (errors b jobs ws).get) :
    List.Forall₂ (Enforce b) jobs ws := by
  apply (all ..).mpr
  exact ⟨layout.2.2 ok.1, List.forall_mem_iff_get.mpr ok.2⟩

/-- The same trace and witness must work for every position in the
submitted parent. -/
theorem direct (m : Model K) (rate : Nat) {ss : List FlatSpec.Statement}
    {ps : List Part} {jobs : List (Obligation K)} {ws : List Witness}
    {trace : Fin n → Col → K} {xs : List (Wire K n)}
    (red : Reduce m rate ss ps jobs) (layout : Represents trace xs jobs ws)
    (ok : Batching.Correct trace xs (errors m.basis jobs ws).get) :
    List.Forall₂ (Own m rate) ss ps :=
  recover m rate red ⟨ws, exact_checks m.basis layout ok⟩

end RecursiveV3.Links
