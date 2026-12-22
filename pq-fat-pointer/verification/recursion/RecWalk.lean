module

public import RecCircuit

/-!
# Direct versus deferred verification

A walk is the public verifier after fixing one statement, profile and
reduction prefix. It can reject at any stage. A nonfinal continuation
can depend on the actual updated claim. The producer of this walk still
has to be related to the production Fiat–Shamir transcript.
-/

@[expose] public section
namespace RecursiveV3
open Circuit

/-- The public claim immediately after folding, the out-of-domain
evaluation, and the scalar sampled after the query positions. -/
structure Message (K : Type) where
  foldedClaim : K
  outside : K
  lambda : K

inductive Walk (K : Type)
  | reject
  | last (q : Query K) (expected : Index q → K) (terminal : Bool)
  | step (q : Query K) (msg : Message K) (resume : K → Walk K)

/-- A list of these is a work list for the circuit. Empty or unfinished
walks do not issue a successful list. -/
inductive Obligation (K : Type)
  | batch (q : Query K) (lambda value : K)
  | finalRows (q : Query K) (expected : Index q → K)

variable {K : Type} [Field K]

def Message.advance (m : Message K) (value : K) : K :=
  (m.foldedClaim + m.lambda * m.outside) + (m.lambda * m.lambda) * value

def powers (q : Query K) (lambda : K) (i : Index q) := lambda ^ i.val

def total (b : Basis K) (q : Query K) (m : Message K) (w : Witness) : K :=
  ∑ i, powers q m.lambda i * folded b q w i

/-- The standalone walk checks all authentication data immediately.
The terminal bit includes the residual identity and completion of the
native public checks. It is an input to the model. -/
def standalone (b : Basis K) : Walk K → List Witness → Prop
  | .last q expected terminal, [w] =>
    terminal = true ∧ Direct q w ∧ ∀ i, folded b q w i = expected i
  | .step q msg resume, w :: ws =>
    Direct q w ∧ standalone b (resume (msg.advance (total b q msg w))) ws
  | _, _ => False

/-- Honest prover records exactly the nonfinal projections in level order.
This function is used only after successful standalone verification. -/
def collect (b : Basis K) : Walk K → List Witness → List K
  | .step q msg resume, w :: ws =>
    let value := total b q msg w
    value :: collect b (resume (msg.advance value)) ws
  | _, _ => []

/-- Native replay needs no secret openings. Each scalar consumed here
creates an obligation on the same value, including when lambda is zero. -/
def defer : Walk K → List K → Option (List (Obligation K))
  | .last q expected true, [] => some [.finalRows q expected]
  | .step q msg resume, v :: vs =>
    (defer (resume (msg.advance v)) vs).map (.batch q msg.lambda v :: ·)
  | _, _ => none

def Enforce (b : Basis K) : Obligation K → Witness → Prop
  | .batch q l v, w => Gates q w ∧ accumulated b q w (powers q l) = v
  | .finalRows q expected, w => Gates q w ∧ individual b q w expected

def Discharged (b : Basis K) (walk : Walk K) (vs : List K) (ws : List Witness) : Prop :=
  ∃ jobs, defer walk vs = some jobs ∧ List.Forall₂ (Enforce b) jobs ws

theorem job_count {walk : Walk K} {vs : List K} {jobs : List (Obligation K)}
    (h : defer walk vs = some jobs) : jobs.length = vs.length + 1 := by
  induction walk generalizing vs jobs with
  | reject => simp [defer] at h
  | last q expected ok =>
    cases vs <;> cases ok <;> simp [defer] at h
    subst jobs
    rfl
  | step q msg resume ih =>
    cases vs with
    | nil => simp [defer] at h
    | cons v vs =>
      rw [defer] at h
      obtain ⟨rest, sub, rfl⟩ := Option.map_eq_some_iff.mp h
      exact congrArg Nat.succ (ih _ sub)

theorem one_level (b : Basis K) (q : Query K) (msg : Message K)
    (resume : K → Walk K) (v : K) (vs : List K) (w : Witness) (ws : List Witness) :
    Discharged b (.step q msg resume) (v :: vs) (w :: ws) ↔
      (Direct q w ∧ total b q msg w = v) ∧ Discharged b (resume (msg.advance v)) vs ws := by
  unfold Discharged
  rw [defer]
  constructor
  · rintro ⟨jobs, h, good⟩
    obtain ⟨tail, next, rfl⟩ := Option.map_eq_some_iff.mp h
    cases good with
    | cons a rest => exact ⟨(batched_iff ..).mp a, tail, next, rest⟩
  · rintro ⟨h, tail, next, rest⟩
    rw [next]
    exact ⟨_, rfl, .cons ((batched_iff ..).mpr h) rest⟩

/-- For a fixed witness this pins every supplied projection, even when
some continuation ignores its claim. It is an equivalence for every
depth and all adaptive continuations, with no field division. -/
theorem discharge_iff (b : Basis K) (walk : Walk K) (vs : List K) (ws : List Witness) :
    Discharged b walk vs ws ↔ standalone b walk ws ∧ vs = collect b walk ws := by
  induction walk generalizing vs ws with
  | reject => simp [Discharged, defer, standalone]
  | last q expected ok =>
    cases ws with
    | nil => cases ok <;> cases vs <;> simp [Discharged, defer, standalone]
    | cons w ws =>
      cases ws with
      | nil =>
        cases ok <;> cases vs <;>
          simp [Discharged, defer, standalone, collect, Enforce, individual_iff]
      | cons => cases ok <;> cases vs <;> simp [Discharged, defer, standalone]
  | step q msg resume ih =>
    cases ws with
    | nil =>
      constructor
      · rintro ⟨jobs, h, good⟩
        have n := job_count h
        have z := good.length_eq
        rw [n, List.length_nil] at z
        exact False.elim (Nat.succ_ne_zero _ z)
      · simp [standalone]
    | cons w ws =>
      cases vs with
      | nil => simp [Discharged, defer, collect]
      | cons v vs =>
        rw [one_level, ih, standalone, collect, List.cons.injEq]
        constructor
        · rintro ⟨⟨good, rfl⟩, rest, rfl⟩
          exact ⟨⟨good, rest⟩, rfl, rfl⟩
        · rintro ⟨⟨good, rest⟩, rfl, rfl⟩
          exact ⟨⟨good, rfl⟩, rest, rfl⟩

end RecursiveV3
