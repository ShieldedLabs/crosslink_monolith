module

public import FlatAdvice

/-!
# M3-08. Reusing a result from an observed issuance

These are classical records of extraction *attempts*. Issuability alone does
not populate them. The session law, observations, reader and running costs
must be realised in each model. No copying of a private register is built in.
A match is charged to its originating attempt even if that attempt failed.
-/

@[expose] public section
namespace FlatRelay
open FlatSpec FlatContract
open scoped ENNReal

/-- A single system and caller-selected configuration apply throughout.
    For a different configuration start another journal. -/
structure Entry where
  request : Request
  reply : Reply

def exactPair (r t : Request) : Bool :=
  decide (r.statement = t.statement ∧ r.proof = t.proof)

@[simp] theorem exactPair_iff (r t : Request) : exactPair r t = true ↔ r = t := by
  cases r
  cases t
  simp [exactPair]

def lookup (log : List Entry) (r : Request) : Option Entry :=
  log.find? (fun a => exactPair a.request r)

theorem hit {log : List Entry} {r : Request} {a : Entry}
    (found : lookup log r = some a) : a ∈ log ∧ a.request = r :=
  ⟨List.mem_of_find?_eq_some found, (exactPair_iff ..).mp
    (List.find?_some (p := fun b : Entry => exactPair b.request r) (l := log) (a := a) found)⟩

theorem miss (log : List Entry) (r : Request) :
    lookup log r = none ↔ ∀ a ∈ log, a.request ≠ r := by
  simp only [lookup, List.find?_eq_none, exactPair_iff]

theorem first {log : List Entry} {r : Request} {a : Entry}
    (found : lookup log r = some a) (later : List Entry) :
    lookup (log ++ later) r = some a := by
  unfold lookup at *
  rw [List.find?_append, found]
  rfl

/-- The fallback is an attempt on an unmatched submission. It can fail.
    The prefix is the number of attempts already recorded at submission. -/
structure Frame where
  submission : Submission
  past : Nat
  fallback : Reply

def seen (log : List Entry) (f : Frame) : Option Entry :=
  lookup (log.take f.past) f.submission.request

def choose (log : List Entry) (f : Frame) : Reply :=
  match seen log f with
  | some a => a.reply
  | none => f.fallback

def finish (log : List Entry) (f : Frame) : Joint :=
  deliver f.submission (choose log f)

@[simp] theorem public_output (log : List Entry) (f : Frame) :
    (finish log f).publicOutput = f.submission := rfl

theorem no_future {log : List Entry} {f : Frame} (ready : f.past ≤ log.length)
    (future : List Entry) : finish (log ++ future) f = finish log f := by
  simp only [finish, choose, seen, List.take_append_of_le_length ready]

theorem unobserved {log : List Entry} {f : Frame}
    (absent : ∀ a ∈ log.take f.past, a.request ≠ f.submission.request) :
    finish log f = deliver f.submission f.fallback := by
  have h : seen log f = none := (miss ..).mpr absent
  simp [finish, choose, h]

theorem replayed {log : List Entry} {f : Frame} {a : Entry}
    (found : seen log f = some a) :
    Opens f.submission.request.statement (finish log f).opening ↔
      ValidReply a.request.statement a.reply := by
  rw [(hit found).2]
  simp only [finish, choose, found, deliver, read_iff]

/-- Maximum n observed attempts and exactly l submissions. A session is
    a measured output record. Monotonicity and prefix bounds constrain the
    router. Causality of the program generating a record needs its own proof. -/
structure Session (n l : Nat) where
  log : List Entry
  frames : Fin l → Frame
  bounded : log.length ≤ n
  ready : ∀ j, (frames j).past ≤ log.length
  ordered : Monotone fun j => (frames j).past

variable {m : Model} {S : System} {c : Config} {B : Budget m}
  {E : Experiment m S c} {n l : Nat} {ε δ : ℝ≥0∞}

def Session.result (s : Session n l) (j : Fin l) := finish s.log (s.frames j)

/-- Charge an invalid or missing reply for an accepted observed pair once.
    Unused indices contribute no event. -/
def BadEntry (S : System) (c : Config) (i : Fin n) : Set (Session n l) :=
  {s | ∃ a, s.log[i.val]? = some a ∧ Accepts S c a.request ∧
      ¬ ValidReply a.request.statement a.reply}

/-- Includes pre-existing certificates even if they have public provenance. -/
def BadFresh (S : System) (c : Config) (j : Fin l) : Set (Session n l) :=
  {s | let f := s.frames j
       seen s.log f = none ∧ Accepts S c f.submission.request ∧
       ¬ ValidReply f.submission.request.statement f.fallback}

def AnyFailure (E : Experiment m S c) (z : E.Auxiliary) : Set (Session n l) :=
  {s | ∃ j, ExtractionFailure E .strict z (s.result j)}

theorem failure_cases (E : Experiment m S c) (z : E.Auxiliary) :
    AnyFailure (n := n) (l := l) E z ⊆
      (⋃ i, BadEntry S c i) ∪ (⋃ j, BadFresh S c j) := by
  rintro s ⟨j, accept, _, bad⟩
  let f := s.frames j
  change Accepts S c f.submission.request at accept
  change ¬ Opens f.submission.request.statement (finish s.log f).opening at bad
  cases found : seen s.log f with
  | none =>
    refine Or.inr (Set.mem_iUnion.mpr ⟨j, found, accept, ?_⟩)
    intro valid
    apply bad
    simp only [finish, choose, found, deliver, read_iff]
    exact valid
  | some a =>
    obtain ⟨mem, eq⟩ := hit found
    obtain ⟨i, idx⟩ := List.mem_iff_getElem?.mp (List.mem_of_mem_take mem)
    obtain ⟨lt, _⟩ := List.getElem?_eq_some_iff.mp idx
    refine Or.inl (Set.mem_iUnion.mpr ⟨⟨i, lt_of_lt_of_le lt s.bounded⟩,
      a, idx, eq.symm ▸ accept, ?_⟩)
    exact fun valid => bad ((replayed found).mpr valid)

/-- One joint law, possibly adaptive and correlated. No independence and
    no multiplication of an earlier error by the number of its copies. -/
theorem lifetime (E : Experiment m S c) (z : E.Auxiliary) (p : PMF (Session n l))
    {record : Fin n → ℝ≥0∞} {fresh : Fin l → ℝ≥0∞}
    (entries : ∀ i, p.toOuterMeasure (BadEntry S c i) ≤ record i)
    (unseen : ∀ j, p.toOuterMeasure (BadFresh S c j) ≤ fresh j) :
    p.toOuterMeasure (AnyFailure E z) ≤ (∑ i, record i) + ∑ j, fresh j := by
  apply (p.toOuterMeasure.mono (failure_cases E z)).trans
  apply (MeasureTheory.measure_union_le (μ := p.toOuterMeasure) _ _).trans
  refine add_le_add ?_ ?_
  · exact (MeasureTheory.measure_iUnion_fintype_le p.toOuterMeasure _).trans
      (Finset.sum_le_sum fun i _ => entries i)
  · exact (MeasureTheory.measure_iUnion_fintype_le p.toOuterMeasure _).trans
      (Finset.sum_le_sum fun j _ => unseen j)

/-- Charge the payload for this explicit representation with no sharing,
    without claiming an implementation memory estimate. Metadata, working
    space and the public program need separate charges. -/
def entryBytes (a : Entry) : Nat :=
  a.request.statement.length + a.request.proof.length + (a.reply.getD []).length

def payload (log : List Entry) : Nat := (log.map entryBytes).sum

theorem full_payload {a : Entry} {s : Statement}
    (same : a.request.statement = s.encode) (n : s.seats.val = 1024)
    (k : s.signers.card = 1024) (ok : ValidReply a.request.statement a.reply) :
    entryBytes a = 6886852 + a.request.proof.length := by
  rw [same] at ok
  obtain ⟨bytes, eq, len⟩ := full_reply n k ok
  simp only [entryBytes, same, eq, Option.getD_some, len, Statement.encode_length]
  omega

theorem retained {log : List Entry} {a : Entry} (mem : a ∈ log) :
    entryBytes a ≤ payload log := by
  exact List.single_le_sum (fun x _ => Nat.zero_le x) _ (List.mem_map_of_mem mem)

/-- Example charging discipline for a literal journal. Reserve its payload
    in addition to all work, working memory, advice and queries. The unit
    model charges at least one step per byte stored. A separate realisation
    must pay for comparisons, output, decoding and all quantum operations. -/
structure Work where
  publicRun : Cost
  capture : Cost
  unmatched : Cost
  routing : Cost

def Work.total (w : Work) (log : List Entry) : Cost :=
  plus (plus (plus w.publicRun w.capture) (plus w.unmatched w.routing))
    ⟨payload log, 8 * payload log, 0, 0, 0, 0, 0, 0, 0⟩

theorem retention_budget {w : Work} {cap : Cost} {log : List Entry} {a : Entry}
    (paid : (w.total log).fits cap) (mem : a ∈ log) :
    8 * entryBytes a ≤ cap.storageBits ∧ entryBytes a ≤ cap.steps := by
  have h := retained mem
  have h' := fits_right paid
  simp only [Cost.fits] at h'
  omega

/-- One selected submission from an entire run, possibly chosen in response
    to that run. The public law must include any effects of observation.
    Cost bounds must hold on every supported run, including failures. -/
structure Account (E : Experiment m S c) (a : E.Program) (e : E.Extractor)
    (z : E.Auxiliary) (n l : Nat) where
  law : PMF (Session n l)
  select : Session n l → Fin l
  work : Session n l → Work
  runCost : ∀ s ∈ law.support, (E.runCost a z).fits (work s).publicRun
  paid : ∀ s ∈ law.support, ((work s).total s.log).fits (E.jointCost a e z)
  realised : E.joint a e z = law.map fun s => s.result (select s)

def Account.report {a : E.Program} {e : E.Extractor} {z : E.Auxiliary}
    (t : Account E a e z n l) (s : Session n l) : Submission :=
  (s.frames (t.select s)).submission

theorem Account.public_law {a : E.Program} {e : E.Extractor} {z : E.Auxiliary}
    (t : Account E a e z n l) :
    (E.joint a e z).map Joint.publicOutput = t.law.map t.report := by
  rw [t.realised, PMF.map_comp]
  rfl

theorem Account.pays {a : E.Program} {e : E.Extractor} {z : E.Auxiliary}
    (t : Account E a e z n l) (cap : (E.jointCost a e z).fits B.extractor)
    {s : Session n l} (supported : s ∈ t.law.support)
    {x : Entry} (stored : x ∈ s.log) :
    8 * entryBytes x ≤ B.extractor.storageBits ∧ entryBytes x ≤ B.extractor.steps :=
  retention_budget (fits_trans (t.paid s supported) cap) stored

/-- Applying the bound to M2 preserves the order of program and input
    quantifiers. Neither per-input programs nor conditioning on acceptance
    suffice. This is a composition rule with explicit remaining premises. -/
theorem strict_of_session (live : Live E B)
    {record : Fin n → ℝ≥0∞} {fresh : Fin l → ℝ≥0∞}
    (lt : ((∑ i, record i) + ∑ j, fresh j) + δ < 1)
    (realise : ∀ a, (∃ z, InScope E B a z) → ∃ e, ∀ z, InScope E B a z →
      ∃ t : Account E a e z n l,
        (E.jointCost a e z).fits B.extractor ∧
        Close (E.run a z) (t.law.map t.report) δ ∧
        (∀ i, t.law.toOuterMeasure (BadEntry S c i) ≤ record i) ∧
        (∀ j, t.law.toOuterMeasure (BadFresh S c j) ≤ fresh j)) :
    KnowledgeSoundness E B .strict ((∑ i, record i) + ∑ j, fresh j) δ := by
  refine ⟨live, lt, ?_⟩
  intro a active
  obtain ⟨e, works⟩ := realise a active
  refine ⟨e, ?_⟩
  intro z scope
  obtain ⟨t, fits, near, entries, unseen⟩ := works z scope
  refine ⟨fits, t.public_law.symm ▸ near, ?_⟩
  rw [t.realised, PMF.toOuterMeasure_map_apply]
  apply le_trans _ (lifetime E z t.law entries unseen)
  exact t.law.toOuterMeasure.mono fun s bad => ⟨t.select s, bad⟩

end FlatRelay
