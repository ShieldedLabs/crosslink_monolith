module

public import FlatArchive

/-!
# M3-08. A passive recorder and the part that remains open

The recorder receives only chronological classical notices. It first tries
a previously validated batch. The fallback can use its own coins, earlier
notices and the current public submission. A fallback that can do more
needs its own explicit access justification. No opening is sent to the
client. A missing submission is always represented by a rejected request.
-/

@[expose] public section
namespace FlatOrigin
open FlatSpec FlatContract FlatRelay

def blank : Submission := ⟨⟨[], []⟩, []⟩

theorem blank_rejected (S : System) (c : Config) : ¬ Accepts S c blank.request :=
  fun ok => (by decide : (0 : Nat) ≠ 238) ok.2.1

def selectAt (xs : List Public) (i : Nat) : Submission :=
  match xs[i]? with
  | some (.submitted sub) => sub
  | _ => blank

/-- The seed is drawn once for the chosen program, with no auxiliary
    argument. All attempts may depend on the same random choice. This is
    a family of passive classical readouts, even for a quantum client. -/
structure Fallback (m : Model) where
  Code : Type
  Seed : Type
  draw : Code → PMF Seed
  onMiss : Code → Seed → List Notice → Submission → Reply

noncomputable abbrev noOtherAccess (m : Model) : Fallback m where
  Code := Unit
  Seed := Unit
  draw _ := PMF.pure ()
  onMiss _ _ _ _ := none

variable {m : Model} (R : Fallback m)

def route (e : R.Code) (seed : R.Seed) (earlier : List Notice) (x : Submission) : Reply :=
  match saved earlier x.request.statement with
  | some raw => some raw
  | none => R.onMiss e seed earlier x

def answer (e : R.Code) (seed : R.Seed) (xs : List Notice) (i : Nat) : Joint :=
  let x := selectAt (xs.map Notice.message) i
  deliver x (route R e seed (xs.take i) x)

/-- Equal histories through this submission give identical outputs. The
    continuation, client state and future service calls are inaccessible. -/
theorem answer_prefix (e : R.Code) (seed : R.Seed) (xs : List Notice) (i : Nat) :
    answer R e seed (xs.take (i+1)) i = answer R e seed xs i := by
  have eq : selectAt ((xs.take (i+1)).map Notice.message) i =
      selectAt (xs.map Notice.message) i := by
    simp [selectAt]
  simp only [answer, eq, List.take_take, Nat.min_eq_left (Nat.le_succ _)]

theorem no_future (e : R.Code) (seed : R.Seed) (xs ys : List Notice)
    (i : Nat) (live : i < xs.length) :
    answer R e seed (xs ++ ys) i = answer R e seed xs i := by
  rw [← answer_prefix R e seed (xs ++ ys), List.take_append_of_le_length live, answer_prefix]

/-- Even the fallback can see only the released messages when there has
    been no valid managed input. A private prover call and an imported
    pair therefore give the same answer on the same public history. -/
def released (xs : List Public) := xs.map fun p => Notice.mk p none

theorem no_receipts (xs : List Event) (absent : ∀ st, ¬ Covered xs st) :
    xs.map observe = released (xs.map publicEvent) := by
  unfold released
  rw [List.map_map]
  apply List.map_congr_left
  intro v mem
  have h : (observe v).signed = none := by
    cases eq : (observe v).signed with
    | none => rfl
    | some b =>
      obtain ⟨ok, out, event⟩ := (receipt v b).mp eq
      exact False.elim (absent b.statement ⟨b, out, event ▸ mem, ok, rfl⟩)
  change observe v = ⟨(observe v).message, none⟩
  rw [← h]

theorem cold_start (e : R.Code) (seed : R.Seed) (xs : List Event) (x : Submission)
    (absent : ∀ st, ¬ Covered xs st) :
    route R e seed (xs.map observe) x = R.onMiss e seed (released (xs.map publicEvent)) x := by
  rw [route, (miss_iff ..).mpr (absent _), no_receipts xs absent]

theorem bad_iff (e : R.Code) (seed : R.Seed) (xs : List Event) (x : Submission) :
    ¬ ValidReply x.request.statement (route R e seed (xs.map observe) x) ↔
      ¬ Covered xs x.request.statement ∧
      ¬ ValidReply x.request.statement (R.onMiss e seed (xs.map observe) x) := by
  rw [← miss_iff]
  unfold route
  cases h : saved (xs.map observe) x.request.statement with
  | none => simp
  | some raw => simp [hit_valid h]

abbrev Play := List Event × R.Seed

def submission (xs : List Event) (i : Nat) := selectAt (xs.map publicEvent) i

def report (e : R.Code) (p : Play R) (i : Nat) : Joint :=
  answer R e p.2 (p.1.map observe) i

theorem public_report (e : R.Code) (p : Play R) (i : Nat) :
    (report R e p i).publicOutput = submission p.1 i := by
  simp only [report, answer, deliver, submission, List.map_map]
  rfl

def Unresolved (S : System) (c : Config) (e : R.Code) (p : Play R) (i : Nat) : Prop :=
  let x := submission p.1 i
  Accepts S c x.request ∧ ¬ Covered (p.1.take i) x.request.statement ∧
    ¬ ValidReply x.request.statement (R.onMiss e p.2 ((p.1.take i).map observe) x)

/-- Exact equality of failure events, including in the presence of
    previous public issuances. Nothing is excused as a copy. -/
theorem failure_iff {S : System} {c : Config} (E : Experiment m S c) (z : E.Auxiliary)
    (e : R.Code) (p : Play R) (i : Nat) :
    ExtractionFailure E .strict z (report R e p i) ↔ Unresolved R S c e p i := by
  rw [ExtractionFailure, public_report]
  have eq : report R e p i = deliver (submission p.1 i)
      (route R e p.2 ((p.1.take i).map observe) (submission p.1 i)) := by
    simp only [report, answer, submission, List.map_map, List.map_take]
    rfl
  rw [eq]
  simp only [Prior, not_false_eq_true, true_and, deliver, FlatRelay.read_iff, bad_iff, Unresolved]

theorem unresolved_lt (S : System) (c : Config) (e : R.Code) (p : Play R) (i : Nat)
    (h : Unresolved R S c e p i) : i < p.1.length := by
  by_contra! large
  apply blank_rejected S c
  have blankEq : submission p.1 i = blank := by
    unfold submission selectAt
    rw [List.getElem?_eq_none (by simpa using large)]
  exact blankEq ▸ h.1

end FlatOrigin
