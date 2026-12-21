module

public import FlatRelay

/-!
# M3-08. A public relay that did not observe issuance

An explicit test experiment for one fixed public forwarding program.
A candidate extraction program sees the two supplied byte strings. No source
witness, hidden proof transcript, issuance state or membership proof goes to
it. The model, admissible programs and costs are parameters. A distribution
and a cost label alone are not proof of an implementation or resource bound.
-/

@[expose] public section
namespace FlatRelay
open FlatSpec FlatContract
open scoped ENNReal

/-- Conservative addition also charges for simultaneous storage. -/
def plus (a b : Cost) : Cost :=
  ⟨a.steps + b.steps, a.storageBits + b.storageBits, a.adviceBits + b.adviceBits,
   a.hashQueries + b.hashQueries, a.signingQueries + b.signingQueries,
   a.provingQueries + b.provingQueries, a.gates + b.gates, a.qubits + b.qubits,
   a.coherentHashQueries + b.coherentHashQueries⟩

theorem fits_trans {a b c : Cost} (ab : a.fits b) (bc : b.fits c) : a.fits c := by
  unfold Cost.fits at *
  omega

theorem fits_left {a b cap : Cost} (h : (plus a b).fits cap) : a.fits cap := by
  simp only [Cost.fits, plus] at *
  omega

theorem fits_right {a b cap : Cost} (h : (plus a b).fits cap) : b.fits cap := by
  simp only [Cost.fits, plus] at *
  omega

/-- This particular test counts one output step and one step per copied byte,
    charging the payload as both advice and storage. The input is two byte
    slices with public lengths. Budgets using different units need a bridge. -/
def copyCost (n : Nat) : Cost := ⟨1+n, 8*n, 8*n, 0, 0, 0, 0, 0, 0⟩

def bill (r : Request) : Cost := copyCost (r.statement.length + r.proof.length)

theorem fits_max {r : Request} (fits : FitsPrior r) :
    (bill r).fits (copyCost 1048814) := by
  simp only [FitsPrior, Cost.fits, bill, copyCost] at *
  omega

/-- A model-specific *family* of allowable programs, fixed before making a
    knowledge claim. Each program sees only the public pair. The cost must
    cover all work including preprocessing, advice and delivering its reply.
    The interpretation of programs as efficient algorithms needs justification. -/
structure Readers (m : Model) where
  Code : Type
  run : Code → Request → PMF Reply
  cost : Code → Request → Cost

/-- Which auxiliary inputs exist is separate from which data the program
    can read. Past issuance as a proposition gives no witness to the reader. -/
structure Source (S : System) (c : Config) where
  allowed : Request → Prop
  history : {r // allowed r} → List Request
  issued : ∀ z r, r ∈ history z → Issuable S c r

def arbitraryPrior (S : System) (c : Config) : Source S c where
  allowed := FitsPrior
  history _ := []
  issued := by simp

/-- Only previously issued tuples, with that exact pair in the public
    history. The proof of eligibility is erased and never sent to a reader. -/
def priorIssue (S : System) (c : Config) : Source S c where
  allowed := Issuable S c
  history z := [z.val]
  issued := by
    intro z r mem
    obtain rfl := List.mem_singleton.mp mem
    exact z.property

variable {m : Model} {S : System} {c : Config} {B : Budget m}
  {R : Readers m} {P : Source S c} {ε δ : ℝ≥0∞}

def deliver (x : Submission) (reply : Reply) : Joint :=
  ⟨x, readReply x.request.statement reply⟩

theorem marginal (x : Submission) (p : PMF Reply) :
    (p.map (deliver x)).map Joint.publicOutput = PMF.pure x := by
  rw [PMF.map_comp]
  exact PMF.map_const ..

theorem close_same (p : PMF Submission) (loss : ℝ≥0∞) : Close p p loss := by
  intro ev
  exact ⟨le_self_add, le_self_add⟩

/-- A single relay, forwarding the pair exactly. There is no invocation
    of an original prover in either marginal or in the joint experiment. -/
noncomputable def prior (P : Source S c) (R : Readers m) : Experiment m S c where
  Program := Unit
  Auxiliary := {r // P.allowed r}
  Extractor := R.Code
  history := P.history
  issued := P.issued
  run _ z := PMF.pure ⟨z.val, []⟩
  runCost _ z := bill z.val
  joint _ e z := (R.run e z.val).map (deliver ⟨z.val, []⟩)
  jointCost _ e z := plus (bill z.val) (R.cost e z.val)

theorem covers_public (S : System) (c : Config) (R : Readers m)
    (fits : (copyCost 1048814).fits B.adversary) :
    CoversPairs (prior (arbitraryPrior S c) R) B := by
  intro r ok
  refine ⟨(), ⟨r, ok⟩, fits_trans (fits_max ok) fits, ?_⟩
  intro y hy
  exact (PMF.mem_support_pure_iff ..).mp hy

/-- The same program must work on every permitted in-budget pair. A
    different program chosen for each certificate would not be enough. -/
def PublicOpening (P : Source S c) (R : Readers m) (B : Budget m) (ε : ℝ≥0∞) : Prop :=
  ∃ e, ∀ r, P.allowed r → (bill r).fits B.adversary →
    (plus (bill r) (R.cost e r)).fits B.extractor ∧
    (Accepts S c r →
      (R.run e r).toOuterMeasure {x | ¬ ValidReply r.statement x} ≤ ε)

/-- No distribution loss is necessary for this relay. The raw criterion on
    the right is checkable against the existing application specification. -/
theorem strict_iff (possible : ∃ r, P.allowed r ∧ (bill r).fits B.adversary)
    (lt : ε + δ < 1) :
    KnowledgeSoundness (prior P R) B .strict ε δ ↔ PublicOpening P R B ε := by
  obtain ⟨r₀, allowed₀, fits₀⟩ := possible
  have active : ∃ z, InScope (prior P R) B () z := ⟨⟨r₀, allowed₀⟩, fits₀⟩
  constructor
  · intro h
    obtain ⟨e, works⟩ := h.2.2 () active
    refine ⟨e, ?_⟩
    intro r allowed fits
    obtain ⟨cost, _, bound⟩ := works ⟨r, allowed⟩ fits
    refine ⟨cost, ?_⟩
    intro ok
    change ((R.run e r).map (deliver ⟨r, []⟩)).toOuterMeasure _ ≤ ε at bound
    rw [PMF.toOuterMeasure_map_apply] at bound
    apply le_trans _ bound
    apply (R.run e r).toOuterMeasure.mono
    intro x bad
    exact ⟨ok, id, fun h => bad ((read_iff ..).mp h)⟩
  · rintro ⟨e, works⟩
    refine ⟨⟨(), active⟩, lt, ?_⟩
    intro _ _
    refine ⟨e, ?_⟩
    intro z scope
    obtain ⟨cost, bound⟩ := works z.val z.property scope
    refine ⟨cost, ?_, ?_⟩
    · rw [show ((prior P R).joint _ e z).map Joint.publicOutput =
          PMF.pure ⟨z.val, []⟩ from marginal _ _]
      exact close_same _ _
    · change ((R.run e z.val).map (deliver ⟨z.val, []⟩)).toOuterMeasure _ ≤ ε
      rw [PMF.toOuterMeasure_map_apply]
      by_cases ok : Accepts S c z.val
      · apply le_trans _ (bound ok)
        apply (R.run e z.val).toOuterMeasure.mono
        intro x fail
        exact fun valid => fail.2.2 ((read_iff ..).mpr valid)
      · have empty : (deliver ⟨z.val, []⟩ ⁻¹'
            {x | ExtractionFailure (prior P R) .strict z x}) = ∅ := by
          apply Set.eq_empty_of_forall_notMem
          intro x fail
          exact ok fail.1
        rw [empty, MeasureTheory.measure_empty]
        exact zero_le

/-- Even a single genuine issuer makes prior proofs a nonempty test. -/
theorem genuine {generation : ℝ≥0∞} (complete : Complete S c generation) :
    ∃ r, Issuable S c r := by
  obtain ⟨s, w, _, _, ok⟩ := valid_nonempty
  have valid := (checkWitness_iff ..).mp ok
  obtain ⟨p, made, accepted⟩ := complete.generates S c valid
  exact ⟨⟨s.encode, p⟩, s, w, rfl, valid, made, accepted⟩

/-- In particular no extra assumption about arbitrary malformed prior
    certificates is needed for this consequence at the v4 profile. -/
theorem v4_issued (R : Readers m) (fits : (copyCost 1048814).fits B.adversary)
    (complete : Complete FlatProtocol.candidate FlatProtocol.cfg 0) (lt : ε + δ < 1) :
    KnowledgeSoundness (prior (priorIssue FlatProtocol.candidate FlatProtocol.cfg) R)
        B .strict ε δ ↔
    PublicOpening (priorIssue FlatProtocol.candidate FlatProtocol.cfg) R B ε := by
  obtain ⟨r, h⟩ := genuine complete
  have ok : Accepts FlatProtocol.candidate FlatProtocol.cfg r := by
    obtain ⟨_, _, _, _, _, ok⟩ := h
    exact ok
  exact strict_iff ⟨r, h, fits_trans (fits_max (prior_size FlatProtocol.candidate_format ok)) fits⟩ lt


/-- The same conclusion applies to a *larger* experiment if this relay
    is covered and the projected extraction can actually be run from the
    pair alone. Realising this interface includes the cost of simulation.
    Projecting the opening preserves neither a hidden log nor any privileged
    capability. Those would require a different, justified model. -/
structure PublicSlice (P : Source S c) (R : Readers m) (E : Experiment m S c)
    (B : Budget m) where
  relay : E.Program
  input : Request → E.Auxiliary
  project : E.Extractor → R.Code
  scope : ∀ r, P.allowed r → (bill r).fits B.adversary → InScope E B relay (input r)
  copies : ∀ r, P.allowed r → (bill r).fits B.adversary →
    ∀ y ∈ (E.run relay (input r)).support, y.request = r
  implements : ∀ e r, P.allowed r → (bill r).fits B.adversary →
    (E.jointCost relay e (input r)).fits B.extractor →
    (plus (bill r) (R.cost (project e) r)).fits B.extractor ∧
    (E.joint relay e (input r)).map Joint.opening =
      (R.run (project e) r).map (readReply r.statement)

/-- Only the change in the public output law can charge extra error here.
    A projection cannot condition on whether the verification succeeded. -/
theorem PublicSlice.necessary {E : Experiment m S c} (v : PublicSlice P R E B)
    (possible : ∃ r, P.allowed r ∧ (bill r).fits B.adversary)
    (strict : KnowledgeSoundness E B .strict ε δ) :
    PublicOpening P R B (ε + δ) := by
  obtain ⟨r₀, ok₀, fits₀⟩ := possible
  obtain ⟨e, joint⟩ := strict.2.2 v.relay ⟨_, v.scope r₀ ok₀ fits₀⟩
  refine ⟨v.project e, ?_⟩
  intro r allowed fits
  obtain ⟨cost, near, failed⟩ := joint _ (v.scope r allowed fits)
  obtain ⟨budget, same⟩ := v.implements e r allowed fits cost
  refine ⟨budget, ?_⟩
  intro ok
  let changed := {x : Submission | x.request ≠ r}
  have zero : (E.run v.relay (v.input r)).toOuterMeasure changed = 0 := by
    apply (PMF.toOuterMeasure_apply_eq_zero_iff ..).mpr
    exact Set.disjoint_left.mpr fun y mem neq => neq (v.copies r allowed fits y mem)
  have rare := (near changed).2
  rw [zero, zero_add, PMF.toOuterMeasure_map_apply] at rare
  let miss := {x : Option Opening | ¬ Opens r.statement x}
  have pre : {x : Reply | ¬ ValidReply r.statement x} = readReply r.statement ⁻¹' miss := by
    ext x
    exact not_congr (read_iff ..).symm
  rw [pre, ← PMF.toOuterMeasure_map_apply, ← same, PMF.toOuterMeasure_map_apply]
  let μ := (E.joint v.relay e (v.input r)).toOuterMeasure
  let fail := {x | ExtractionFailure E .strict (v.input r) x}
  apply le_trans (μ.mono (s₂ := fail ∪ (Joint.publicOutput ⁻¹' changed)) ?_)
  · exact (MeasureTheory.measure_union_le (μ := μ) _ _).trans (add_le_add failed rare)
  · intro x bad
    by_cases h : x.publicOutput.request = r
    · refine Or.inl ⟨h.symm ▸ ok, id, ?_⟩
      rw [h]
      exact bad
    · exact Or.inr h

/-- A reply-free control. It has no secret state and cannot open anything.
    Its only purpose is to distinguish the two logical requirements. -/
noncomputable def silent (m : Model) : Readers m where
  Code := Unit
  run _ _ := PMF.pure none
  cost _ _ := ⟨1, 0, 0, 0, 0, 0, 0, 0, 0⟩

/-- Truth of all recorded issuances and an exact public marginal still
    do not supply extraction. This uses a nonempty source of genuine
    certificates and the unmodified M2 definitions of *both* rules. -/
theorem issued_control (S : System) (c : Config) (B : Budget m)
    (possible : ∃ r, Issuable S c r ∧ (bill r).fits B.adversary)
    (cost : ∀ r, Issuable S c r → (bill r).fits B.adversary →
       (plus (bill r) ((silent m).cost () r)).fits B.extractor) :
    let experiment := prior (priorIssue S c) (silent m)
    KnowledgeSoundness experiment B .issuedOnly 0 0 ∧
      ∀ err loss, ¬ KnowledgeSoundness experiment B .strict err loss := by
  obtain ⟨r, ok, fits⟩ := possible
  let game := prior (priorIssue S c) (silent m)
  constructor
  · refine ⟨⟨(), ⟨r, ok⟩, fits⟩, by simp, ?_⟩
    intro _ _
    refine ⟨(), ?_⟩
    intro z hz
    refine ⟨cost z.val z.property hz, ?_, ?_⟩
    · rw [show (game.joint _ () z).map Joint.publicOutput = PMF.pure ⟨z.val, []⟩ from
            marginal _ _]
      exact close_same _ _
    · suffices (game.joint () () z).toOuterMeasure
          {x | ExtractionFailure game .issuedOnly z x} = 0 from this.le
      rw [PMF.toOuterMeasure_apply_eq_zero_iff]
      apply Set.disjoint_left.mpr
      intro x hx bad
      obtain ⟨b, _, rfl⟩ := (PMF.mem_support_map_iff ..).mp hx
      exact bad.2.1 (List.mem_singleton_self _)
  · intro err loss strict
    obtain ⟨e, works⟩ := (strict_iff
      (P := priorIssue S c) (R := silent m) ⟨r, ok, fits⟩ strict.2.1).mp strict
    obtain ⟨_, fails⟩ := works r ok fits
    obtain ⟨_, _, _, _, _, accepted⟩ := ok
    have bad := fails accepted
    have one : ((silent m).run e r).toOuterMeasure
        {x | ¬ ValidReply r.statement x} = 1 := by
      apply (PMF.toOuterMeasure_apply_eq_one_iff ..).mpr
      intro x hx
      have hx' : x = none := (PMF.mem_support_pure_iff ..).mp hx
      simp [hx', ValidReply]
    rw [one] at bad
    exact (not_lt_of_ge (bad.trans le_self_add)) strict.2.1

end FlatRelay
