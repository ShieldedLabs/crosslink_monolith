module

public import FlatIssuance

/-!
# M3-08. A concrete observation policy for classical proving calls

A recorder is given public certificates. Only if an actual proving call
exposes its input to the security experiment may the recorder also receive
that classical input. A private signing key, an unmeasured quantum state,
a secret log and an existential issuance proof are not inputs to this code.

This suffices for a subset of observed replays. It is not a proposed change
to the wire format, a logging requirement for nodes or an assumption that
all proving calls are visible.
-/

@[expose] public section
namespace FlatRelay
open FlatSpec FlatContract
open scoped ENNReal

inductive Observation where
  | publicPair (pair : Request)
  | provingCall (pair : Request) (visibleInput : Bytes)

/-- Validate an actually visible signed batch before retaining it. Failed
    validation and public-only observations leave the fallback responsible. -/
def retain : Observation → Option Entry
  | .publicPair _ => none
  | .provingCall r input =>
    if Disclosed.check r.statement input then some ⟨r, some input⟩ else none

def journal (xs : List Observation) : List Entry := xs.filterMap retain

@[simp] theorem public_only (pairs : List Request) :
    journal (pairs.map Observation.publicPair) = [] := by
  induction pairs with
  | nil => rfl
  | cons x xs ih => simp [journal, retain] at ih ⊢

theorem journal_append (earlier later : List Observation) :
    journal (earlier ++ later) = journal earlier ++ journal later := List.filterMap_append

theorem journal_mem (a : Entry) (xs : List Observation) :
    a ∈ journal xs ↔ ∃ input, Observation.provingCall a.request input ∈ xs ∧
      a.reply = some input ∧ Disclosed.check a.request.statement input = true := by
  rw [journal, List.mem_filterMap]
  constructor
  · rintro ⟨obs, mem, eq⟩
    cases obs with
    | publicPair => contradiction
    | provingCall r input =>
      simp only [retain] at eq
      split at eq
      · cases eq
        exact ⟨input, mem, rfl, by assumption⟩
      · contradiction
  · rintro ⟨input, mem, rep, ok⟩
    refine ⟨_, mem, ?_⟩
    simp only [retain, ok, ↓reduceIte, ← rep]

/-- For this recorder a hit requires a literal prior pair with an actual
    validated input. A history containing only public pairs never suffices. -/
theorem observed_iff (xs : List Observation) (r : Request) :
    (∃ a, lookup (journal xs) r = some a) ↔
      ∃ input, Observation.provingCall r input ∈ xs ∧
        Disclosed.check r.statement input = true := by
  constructor
  · rintro ⟨a, match_⟩
    obtain ⟨mem, rfl⟩ := hit match_
    obtain ⟨input, mem, _, ok⟩ := (journal_mem ..).mp mem
    exact ⟨input, mem, ok⟩
  · rintro ⟨input, mem, ok⟩
    cases found : lookup (journal xs) r with
    | some a => exact ⟨a, rfl⟩
    | none =>
      have recorded : (⟨r, some input⟩ : Entry) ∈ journal xs :=
        (journal_mem ..).mpr ⟨input, mem, rfl, ok⟩
      exact False.elim ((miss ..).mp found _ recorded rfl)

/-- Every exact later copy can use the retained result, even in a longer
    history. The only prefix counted here ends just before submission. -/
theorem observed_opens {earlier : List Observation} {f : Frame} {input : Bytes}
    (ready : f.past = (journal earlier).length)
    (visible : Observation.provingCall f.submission.request input ∈ earlier)
    (valid : Disclosed.check f.submission.request.statement input = true)
    (later : List Observation) :
    Opens f.submission.request.statement (finish (journal (earlier ++ later)) f).opening := by
  obtain ⟨a, found⟩ := (observed_iff earlier _).mpr ⟨input, visible, valid⟩
  rw [journal_append, no_future ready.le]
  have earlierHit : seen (journal earlier) f = some a := by
    simpa only [seen, ready, List.take_length] using found
  obtain ⟨bytes, _, eq, checked⟩ := (journal_mem ..).mp (hit found).1
  exact (replayed earlierHit).mpr ⟨bytes, eq, checked⟩

variable {m : Model} {S : System} {c : Config} {E : Experiment m S c} {n l : Nat}

/-- Soundness of the byte check makes the matched contribution exactly
    zero. This assumption concerns the content of the log only. Realising
    the law, authorising observations and paying for them remain separate. -/
theorem checked_entries (S : System) (c : Config) (p : PMF (Session n l))
    (built : ∀ s ∈ p.support, ∃ xs, s.log = journal xs) (i : Fin n) :
    p.toOuterMeasure (BadEntry S c i) = 0 := by
  apply (PMF.toOuterMeasure_apply_eq_zero_iff ..).mpr
  apply Set.disjoint_left.mpr
  rintro s supported ⟨a, index, _, bad⟩
  have mem := List.mem_iff_getElem?.mpr (show ∃ k, s.log[k]? = some a from ⟨_, index⟩)
  obtain ⟨xs, eq⟩ := built s supported
  rw [eq] at mem
  obtain ⟨bytes, _, rep, ok⟩ := (journal_mem ..).mp mem
  exact bad ⟨bytes, rep, ok⟩

theorem checked_lifetime (E : Experiment m S c) (z : E.Auxiliary) (p : PMF (Session n l))
    (built : ∀ s ∈ p.support, ∃ xs, s.log = journal xs)
    {fresh : Fin l → ℝ≥0∞}
    (unseen : ∀ j, p.toOuterMeasure (BadFresh S c j) ≤ fresh j) :
    p.toOuterMeasure (AnyFailure E z) ≤ ∑ j, fresh j := by
  simpa using lifetime E z p (record := fun _ => 0)
    (fun i => (checked_entries S c p built i).le) unseen

end FlatRelay
