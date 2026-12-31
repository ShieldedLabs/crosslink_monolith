module

public import RecRelay

/-!
# The shape premises as a public guard

`Packed.Reads` and `Follows` are obligations on every successful native
replay: the reduction prefix has the counted length, and the deferred
queries follow the public ladder. This file shows they ask for nothing
beyond a check anyone can make on a walk. Wrapping a replay in that
check never admits a new deferral, makes both premises hold outright,
and the two premises hold for the unwrapped replay exactly when the
wrapper changes none of its successful deferrals. What the native
verifier's replay actually is remains an obligation on the Rust code.
-/

@[expose] public section
namespace RecursiveV3.Guard
open FlatSpec Schedule Capacity Circuit Packed
open Classical

variable {K : Type} [Field K]

/-- What the public ladder fixes for the query at one level. -/
def Fits (rate mu level : Nat) (q : Query K) : Prop :=
  q.Shape ∧ q.depth = depth rate mu level ∧
  q.kind = (if level = 0 then Kind.initial else Kind.subsequent) ∧
  (counts rate mu)[level]? = some q.positions.length

/-- Reject at the first level whose query leaves the ladder, and unless
the walk ends exactly at the last level. Every continuation is guarded. -/
noncomputable def shaped (rate mu : Nat) : Nat → Walk K → Walk K
  | _, .reject => .reject
  | i, .last q expected terminal =>
    if Fits rate mu i q ∧ i = slots mu then .last q expected terminal else .reject
  | i, .step q msg resume =>
    if Fits rate mu i q ∧ i < slots mu then
      .step q msg (fun v => shaped rate mu (i+1) (resume v))
    else .reject

/-- A deferral that survives the guard is a deferral of the original
walk, has one job per remaining level and fits the ladder at each. -/
theorem survives {rate mu : Nat} (w : Walk K) (i : Nat) (vs : List K)
    (jobs : List (Obligation K)) (h : defer (shaped rate mu i w) vs = some jobs) :
    defer w vs = some jobs ∧ i + jobs.length = slots mu + 1 ∧
    ∀ k (lt : k < jobs.length), Fits rate mu (i+k) (query (jobs.get ⟨k, lt⟩)) := by
  induction w generalizing i vs jobs with
  | reject => simp [shaped, defer] at h
  | last q expected terminal =>
    rw [shaped] at h
    split at h
    next c =>
      cases terminal <;> cases vs <;> simp [defer] at h
      subst jobs
      refine ⟨rfl, by simp [c.2], ?_⟩
      intro k lt
      have z : k = 0 := by simpa using lt
      subst z
      simpa [query] using c.1
    next => simp [defer] at h
  | step q msg resume ih =>
    rw [shaped] at h
    split at h
    next c =>
      cases vs with
      | nil => simp [defer] at h
      | cons v vs =>
        rw [defer] at h
        obtain ⟨rest, sub, rfl⟩ := Option.map_eq_some_iff.mp h
        obtain ⟨same, len, fits⟩ := ih _ (i+1) vs rest sub
        refine ⟨by rw [defer, same]; rfl, by simp only [List.length_cons]; omega, ?_⟩
        intro k lt
        cases k with
        | zero => simpa [query] using c.1
        | succ k =>
          have := fits k (by simpa using lt)
          simpa [Nat.add_assoc, Nat.add_comm 1 k] using this
    next => simp [defer] at h

/-- Conversely the guard keeps every deferral that already fits. -/
theorem kept {rate mu : Nat} (w : Walk K) (i : Nat) (vs : List K)
    (jobs : List (Obligation K)) (h : defer w vs = some jobs)
    (len : i + jobs.length = slots mu + 1)
    (fits : ∀ k (lt : k < jobs.length), Fits rate mu (i+k) (query (jobs.get ⟨k, lt⟩))) :
    defer (shaped rate mu i w) vs = some jobs := by
  induction w generalizing i vs jobs with
  | reject => simp [defer] at h
  | last q expected terminal =>
    cases terminal <;> cases vs <;> simp [defer] at h
    subst jobs
    have c : Fits rate mu i q ∧ i = slots mu :=
      ⟨by simpa [query] using fits 0 (by simp), by simpa using len⟩
    rw [shaped]
    split
    · rfl
    · contradiction
  | step q msg resume ih =>
    cases vs with
    | nil => simp [defer] at h
    | cons v vs =>
      rw [defer] at h
      obtain ⟨rest, sub, rfl⟩ := Option.map_eq_some_iff.mp h
      have n := job_count sub
      have c : Fits rate mu i q ∧ i < slots mu :=
        ⟨by simpa [query] using fits 0 (by simp), by
          simp only [List.length_cons] at len; omega⟩
      have next : defer (shaped rate mu (i+1) (resume (msg.advance v))) vs = some rest := by
        refine ih _ (i+1) vs rest sub (by simp only [List.length_cons] at len; omega) ?_
        intro k lt
        have := fits (k+1) (by simpa using lt)
        simpa [Nat.add_assoc, Nat.add_comm 1 k] using this
      rw [shaped]
      split
      · rw [defer, next]; rfl
      · contradiction

omit [Field K] in
/-- Fitting every level from the first is the public schedule. -/
theorem scheduled_iff {rate mu : Nat} (table : (counts rate mu).length = slots mu + 1)
    (jobs : List (Obligation K)) :
    Scheduled rate mu jobs ↔ jobs.length = slots mu + 1 ∧
      ∀ k (lt : k < jobs.length), Fits rate mu k (query (jobs.get ⟨k, lt⟩)) := by
  constructor
  · rintro ⟨req, each⟩
    have n : jobs.length = slots mu + 1 := by
      have := congrArg List.length req
      simpa [requests, table] using this
    refine ⟨n, fun k lt => ?_⟩
    obtain ⟨shape, d, kind⟩ := each ⟨k, lt⟩
    refine ⟨shape, d, kind, ?_⟩
    rw [← req]
    simp [requests, lt]
  · rintro ⟨n, fits⟩
    refine ⟨?_, fun i => ⟨(fits i.val i.isLt).1, (fits i.val i.isLt).2.1, (fits i.val i.isLt).2.2.1⟩⟩
    apply List.ext_getElem?
    intro k
    by_cases lt : k < jobs.length
    · rw [(fits k lt).2.2.2]
      simp [requests, lt]
    · have a : (requests jobs)[k]? = none := by simp [requests]; omega
      have b : (counts rate mu)[k]? = none := by
        rw [List.getElem?_eq_none_iff]; omega
      rw [a, b]

/-- The replay of `m` behind the two public checks: the counted prefix
length, then the ladder of the statement's own stack dimension. -/
noncomputable def replay (m : Model K) (rate : Nat) (s : Statement) (pre : Bytes) : Walk K :=
  if pre.length = childBytes s.seats.val (count s) then
    shaped rate (dimension s).mu 0 (m.replay rate s pre)
  else .reject

/-- The same verifier with the guarded public replay. -/
noncomputable def model (m : Model K) : Model K := { m with replay := replay m }

/-- The guard never admits a deferral the original replay refuses. -/
theorem no_new (m : Model K) {rate : Nat} {s : Statement} {pre : Bytes} {vs : List K}
    {jobs : List (Obligation K)} (h : defer ((model m).replay rate s pre) vs = some jobs) :
    defer (m.replay rate s pre) vs = some jobs := by
  change defer (replay m rate s pre) vs = some jobs at h
  rw [replay] at h
  split at h
  · exact (survives _ 0 vs jobs h).1
  · simp [defer] at h

/-- The guarded replay reads the counted prefix, for every statement. -/
theorem reads (m : Model K) (rate : Nat) (ss : List Statement) : Reads (model m) rate ss := by
  intro s _ pre vs jobs h
  change defer (replay m rate s pre) vs = some jobs at h
  rw [replay] at h
  split at h
  next c => exact c
  next => simp [defer] at h

/-- The guarded replay follows the ladder of every planned statement. -/
theorem follows (m : Model K) {rate mu : Nat} {ss : List Statement}
    (profile : plan rate ss = some mu) : Follows (model m) rate mu ss := by
  obtain ⟨_, allowed, all⟩ := (plan_iff ..).mp profile
  intro s hs pre vs jobs h
  change defer (replay m rate s pre) vs = some jobs at h
  rw [replay, (all s hs).2] at h
  split at h
  · obtain ⟨_, len, fits⟩ := survives _ 0 vs jobs h
    refine (scheduled_iff (ladder allowed).1 jobs).mpr ⟨by omega, fun k lt => ?_⟩
    simpa using fits k lt
  · simp [defer] at h

/-- The two premises on an arbitrary replay say exactly that the guard
changes none of its successful deferrals on the planned statements. -/
theorem premises_iff (m : Model K) {rate mu : Nat} {ss : List Statement}
    (profile : plan rate ss = some mu) :
    (Reads m rate ss ∧ Follows m rate mu ss) ↔
    ∀ s ∈ ss, ∀ pre vs jobs, defer (m.replay rate s pre) vs = some jobs →
      defer ((model m).replay rate s pre) vs = some jobs := by
  obtain ⟨_, allowed, all⟩ := (plan_iff ..).mp profile
  constructor
  · rintro ⟨read, dims⟩ s hs pre vs jobs h
    obtain ⟨n, fits⟩ := (scheduled_iff (ladder allowed).1 jobs).mp (dims s hs pre vs jobs h)
    change defer (replay m rate s pre) vs = some jobs
    rw [replay, (all s hs).2]
    split
    · exact kept _ 0 vs jobs h (by omega) (fun k lt => by simpa using fits k lt)
    · exact absurd (read s hs pre vs jobs h) ‹_›
  · intro same
    exact ⟨fun s hs pre vs jobs h => reads m rate ss s hs pre vs jobs (same s hs pre vs jobs h),
      fun s hs pre vs jobs h => follows m profile s hs pre vs jobs (same s hs pre vs jobs h)⟩

/-- A reduction of the guarded verifier is a reduction of the original. -/
theorem reduce_of_guarded (m : Model K) {rate : Nat} {ss : List Statement} {ps : List Part}
    {jobs : List (Obligation K)} (h : Reduce (model m) rate ss ps jobs) :
    Reduce m rate ss ps jobs := by
  induction h with
  | nil => exact .nil
  | cons e d _ ih => exact .cons e (no_new m d) ih

/-- Under the two premises every reduction survives the guard. -/
theorem reduce_guarded (m : Model K) {rate mu : Nat} {ss : List Statement} {ps : List Part}
    {jobs : List (Obligation K)} (profile : plan rate ss = some mu)
    (read : Reads m rate ss) (dims : Follows m rate mu ss)
    (h : Reduce m rate ss ps jobs) : Reduce (model m) rate ss ps jobs := by
  have same := (premises_iff m profile).mp ⟨read, dims⟩
  clear read dims profile
  induction h with
  | nil => exact .nil
  | @cons s ss p ps vs jobs rest e d _ ih =>
    exact .cons e (same s (by simp) _ _ _ d) (ih fun t ht => same t (by simp [ht]))

/-- The guarded verifier accepts no parent the original refuses. -/
theorem accepted_of_guarded (m : Model K) {rate : Nat} {ss : List Statement} {wire : Bytes}
    (h : Accepted (model m) rate ss wire) : Accepted m rate ss wire := by
  obtain ⟨e, jobs, read, red, size, body⟩ := h
  exact ⟨e, jobs, read, reduce_of_guarded m red, size, body⟩

/-- A verifier whose replays meet the two premises accepts exactly the
parents its guarded form accepts: on parents the guard is invisible. -/
theorem accepted_iff (m : Model K) {rate mu : Nat} {ss : List Statement} {wire : Bytes}
    (profile : plan rate ss = some mu) (read : Reads m rate ss) (dims : Follows m rate mu ss) :
    Accepted m rate ss wire ↔ Accepted (model m) rate ss wire := by
  constructor
  · rintro ⟨e, jobs, frame, red, size, body⟩
    exact ⟨e, jobs, frame, reduce_guarded m profile read dims red, size, body⟩
  · exact accepted_of_guarded m

/-- The ordered relay result for a guarded verifier needs neither shape
premise: the native bridge is the only remaining obligation on bytes. -/
theorem from_openings (m : Model K) {rate : Nat} {ss : List Statement} {e : Envelope}
    {wire : Bytes} {dim : Nat} {jobs : List (Obligation K)} {ws : List Circuit.Witness}
    (flat : Nat → Statement → Bytes → Prop)
    (profile : plan rate ss = some dim)
    (bridge : NativeBridge (model m) rate flat ss)
    (frame : parse rate ss wire = some e) (red : Reduce (model m) rate ss e.parts jobs)
    (ok : List.Forall₂ (Enforce (model m).basis) jobs ws) :
    ∃ fs, Relay.rebuild e.parts jobs ws = some fs ∧ Relay.Matched (model m) rate flat ss wire fs :=
  Relay.from_openings (model m) rate flat profile (reads m rate ss) (follows m profile)
    bridge frame red ok

/-- Honest assembly for a guarded verifier needs no ladder premise. The
body prover, including finite grinding, is still an explicit premise. -/
theorem assemble (m : Model K) {rate : Nat} {ss : List Statement} {ps : List Part} {mu : Nat}
    (profile : plan rate ss = some mu)
    (ready : Ready (slots mu) (sizes ss) ps)
    (children : List.Forall₂ (Own (model m) rate) ss ps)
    (build : ∀ jobs ws, Reduce (model m) rate ss ps jobs →
      List.Forall₂ (Enforce (model m).basis) jobs ws →
      (1 ≤ active jobs ∧ active jobs ≤ 2^18) →
      ∃ body, (model m).proveBody (writeInput rate ss ps jobs) ws = some body ∧
        body.length ≤ cap ∧ (model m).verifyBody (writeInput rate ss ps jobs) body) :
    ∃ wire, Generated (model m) rate ss ps wire ∧ Accepted (model m) rate ss wire :=
  RecursiveV3.assemble (model m) rate profile (follows m profile) ready children build

end RecursiveV3.Guard
