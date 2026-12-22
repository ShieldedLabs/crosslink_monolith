module

public import FlatIssuedExecution

/-!
# M3-08. Public copies without an established origin

A pointwise exception and a uniform extraction guarantee answer different
questions. An accepted pair can be exempt on one input while the same
program must still handle the same bytes on another, uncredited input.
This file gives sufficient conditions for the resulting bounds to agree.
No particular extractor or computational model is assumed to exist.
-/

@[expose] public section
namespace FlatIssued
open FlatSpec FlatContract
open scoped ENNReal

variable {m : Model} {S : System} {c : Config} {E : Experiment m S c}
  {B : Budget m} {ε δ : ℝ≥0∞}

/-- Every in-budget input has an in-budget counterpart for the very same
    program. The counterpart has no credited history. For every extractor
    the full joint law, including the proposed opening, is identical.
    Equality just of public submissions would be insufficient. -/
def CopiesInScope (E : Experiment m S c) (B : Budget m) : Prop :=
  ∀ a z, InScope E B a z → ∃ z', InScope E B a z' ∧ E.history z' = [] ∧
    ∀ e, E.joint a e z = E.joint a e z'

/-- Distribution and cost are kept at z. Only the failure test is transported.
    The one extractor chosen for a must work on both inputs. -/
theorem copies_iff (copies : CopiesInScope E B) :
    KnowledgeSoundness E B .issuedOnly ε δ ↔ KnowledgeSoundness E B .strict ε δ := by
  constructor
  · intro h
    refine ⟨h.1, h.2.1, ?_⟩
    intro a active
    obtain ⟨e, works⟩ := h.2.2 a active
    refine ⟨e, ?_⟩
    intro z scope
    obtain ⟨z', fits, empty, same⟩ := copies a z scope
    obtain ⟨cost, close, _⟩ := works z scope
    refine ⟨cost, close, ?_⟩
    rw [same e]
    have bound := (works z' fits).2.2
    simpa only [ExtractionFailure, Prior, empty, List.not_mem_nil] using bound
  · exact KnowledgeSoundness.allows_issued E B


namespace Inbox
open FlatOrigin FlatRelay

/-- Internal record for a single optional earlier call. A failed call still
    costs a query. The proof of eligibility is erased. Only the service path
    in `setup` can create a marked item. A raw input has no restrictions. -/
structure Item (S : System) (c : Config) (A : Type) where
  answer : Option Request
  side : A
  called : Bool
  possible : called = true → ∃ b, answer ∈ (issue S c b).support

variable {A : Type}

def incoming (o : Option Request) (t : A) : Item S c A :=
  ⟨o, t, false, by simp⟩

/-- Only an accepted, successful answer from the call is credited. -/
noncomputable def log (z : Item S c A) : List Request := by
  classical
  exact match z.answer with
  | none => []
  | some q => if z.called = true ∧ Accepts S c q then [q] else []

theorem logged (z : Item S c A) (q : Request) :
    q ∈ log z ↔ z.called = true ∧ z.answer = some q ∧ Accepts S c q := by
  unfold log
  cases z.answer with
  | none => simp
  | some r =>
    by_cases h : z.called = true ∧ Accepts S c r
    · simp [h, eq_comm (a := r)]
      intro eq
      exact eq.symm ▸ h.2
    · simp only [h, ite_false, List.not_mem_nil, Option.some.injEq, false_iff]
      rintro ⟨bit, rfl, ok⟩
      exact h ⟨bit, ok⟩

theorem uncredited (o : Option Request) (t : A) :
    log (incoming (S := S) (c := c) o t) = [] := by
  apply List.eq_nil_iff_forall_not_mem.mpr
  intro q
  rw [logged]
  simp [incoming]

/-- Arbitrary public submissions and joint outcomes, fixed for each program,
    extractor, answer and side input. Neither receives the call bit or the
    private service argument. The side input can include additional bytes
    or an index for a separately justified physical state. A PMF only describes
    measured outcomes. Supply actual algorithms and valid costs separately. -/
structure Access (m : Model) where
  Side : Type
  Program : Type
  Extractor : Type
  run : Program → Option Request → Side → PMF Submission
  joint : Program → Extractor → Option Request → Side → PMF Joint
  runWork : Program → Option Request → Side → Cost
  jointWork : Program → Extractor → Option Request → Side → Cost
  setupWork : Option Request → Side → Cost

def payload (o : Option Request) : Cost :=
  copyCost (1 + (match o with
    | none => 0
    | some q => q.statement.length + q.proof.length))

/-- Charge a tag byte and the complete public payload as advice and storage
    in both cases. A prior call costs one proving query plus the setup reserve.
    The latter must cover every possible producing call. Work must also pay
    for side information, preprocessing, and all uses of the original program. -/
def meter (o : Option Request) (called : Bool) (setupWork extra : Cost) : Cost :=
  let base := plus (payload o) extra
  let query : Cost := ⟨0, 0, 0, 0, 0, 1, 0, 0, 0⟩
  if called then plus (plus query setupWork) base else base

def charge (z : Item S c A) (setupWork extra : Cost) : Cost :=
  meter z.answer z.called setupWork extra

theorem charged {z : Item S c A} {setupWork extra cap : Cost}
    (paid : (charge z setupWork extra).fits cap) :
    (plus (payload z.answer) extra).fits cap ∧
      (z.called = true → (1 + setupWork.provingQueries + extra.provingQueries ≤
        cap.provingQueries ∧ setupWork.fits cap)) := by
  cases bit : z.called <;>
    simp only [charge, meter, bit, Bool.false_eq_true, ite_false, ite_true, Cost.fits, plus,
      payload, copyCost] at *
  · exact ⟨paid, by simp⟩
  · omega

variable (S c) (D : Access m)

noncomputable def game : Experiment m S c where
  Program := D.Program
  Auxiliary := Item S c D.Side
  Extractor := D.Extractor
  history := log
  issued z q mem := by
    obtain ⟨yes, out, ok⟩ := (logged z q).mp mem
    obtain ⟨b, produced⟩ := z.possible yes
    exact (service_iff ..).mpr ⟨ok, b, out ▸ produced⟩
  run a z := D.run a z.answer z.side
  runCost a z := charge z (D.setupWork z.answer z.side) (D.runWork a z.answer z.side)
  joint a e z := D.joint a e z.answer z.side
  jointCost a e z := charge z (D.setupWork z.answer z.side) (D.jointWork a e z.answer z.side)

/-- Supplying the same bytes on their own consumes the base charge only.
    This claim needs no assumptions about the quality of the extractor. -/
theorem copies (B : Budget m) : CopiesInScope (game S c D) B := by
  intro a z scope
  change (charge z (D.setupWork z.answer z.side) (D.runWork a z.answer z.side)).fits _ at scope
  exact ⟨incoming z.answer z.side, (charged scope).1, uncredited .., fun _ => rfl⟩

theorem equivalent (B : Budget m) :
    KnowledgeSoundness (game S c D) B .issuedOnly ε δ ↔
      KnowledgeSoundness (game S c D) B .strict ε δ :=
  copies_iff (copies S c D B)


/-- Preloaded public information, or a private request to the specified
    proving service. A request fixes its input, never the desired output. -/
inductive Seed (A : Type) where
  | preload (o : Option Request) (t : A)
  | invoke (b : Input) (t : A)

noncomputable def client (m : Model) : Client m where
  Code := Unit
  Aux := Input
  State := Input
  start _ b := b
  act _ b := PMF.pure (.request .managed b (fun _ => b))

/-- The guard makes the mathematical map total on impossible transcripts.
    On every supported outcome `received` below eliminates this guard. It
    checks the actual fixed input, without searching for another witness. -/
noncomputable def fromCall (b : Input) (t : A) (o : Option Request) : Item S c A := by
  classical
  exact if h : o ∈ (issue S c b).support then ⟨o, t, true, fun _ => ⟨b, h⟩⟩
    else incoming o t

theorem received {b : Input} (t : A) {o : Option Request}
    (seen : o ∈ (issue S c b).support) :
    fromCall S c b t o = (⟨o, t, true, fun _ => ⟨b, seen⟩⟩ : Item S c A) := by
  simp [fromCall, seen]

noncomputable def setup : Setup (game S c D) where
  Seed := Seed D.Side
  client := client m
  code _ := ()
  initial
    | .preload _ _ => ⟨[], []⟩
    | .invoke b _ => b
  steps
    | .preload _ _ => 0
    | .invoke _ _ => 1
  attach i ps _ := PMF.pure (match i with
    | .preload o t => incoming o t
    | .invoke b t =>
      match ps with
      | [.received o] => fromCall S c b t o
      | _ => incoming none t)

/-- Every byte pair is possible as prior advice with no receipt, including
    malformed input, a copy of unknown origin or an exact honest result. -/
theorem preload (o : Option Request) (t : D.Side) :
    (setup S c D).draw (Seed.preload o t) =
      PMF.pure ([], incoming o t) := by
  simp only [Setup.draw, Setup.before, setup, history, paths, PMF.pure_bind]
  exact PMF.pure_map _ _

/-- Use the entire honest distribution, including failure. No conditioning
    on eventual verification, transmission or extractor success. -/
theorem invoke (b : Input) (t : D.Side) :
    (setup S c D).draw (Seed.invoke b t) =
      (issue S c b).map fun o => ([Event.call .managed b o], fromCall S c b t o) := by
  simp only [Setup.draw, Setup.before, setup, client, history, paths, PMF.pure_bind, step,
    PMF.pure_map, PMF.bind_map, PMF.bind_bind, Function.comp_def]
  rfl


/-- The setup covers the whole auxiliary type. Each credit in every
    supported draw points to the specific earlier managed call. -/
theorem faithful : (setup S c D).Faithful := by
  constructor
  · intro z
    change Item S c D.Side at z
    obtain ⟨o, t, bit, possible⟩ := z
    cases bit with
    | false =>
      refine ⟨Seed.preload o t, [], ?_⟩
      rw [preload]
      exact (PMF.mem_support_pure_iff ..).mpr rfl
    | true =>
      obtain ⟨b, made⟩ := possible rfl
      refine ⟨Seed.invoke b t, [.call .managed b o], ?_⟩
      rw [invoke]
      exact (PMF.mem_support_map_iff ..).mpr ⟨o, made, by
        rw [received S c t made]
        rfl⟩
  · intro i es z seen q mem
    change Seed D.Side at i
    change q ∈ log z at mem
    cases i with
    | preload o t =>
      rw [preload] at seen
      have h := congrArg Prod.snd ((PMF.mem_support_pure_iff ..).mp seen)
      change z = incoming o t at h
      rw [h, uncredited] at mem
      cases mem
    | invoke b t =>
      rw [invoke] at seen
      obtain ⟨o, made, eq⟩ := (PMF.mem_support_map_iff ..).mp seen
      rw [received S c t made] at eq
      obtain ⟨rfl, rfl⟩ := Prod.mk.inj eq
      obtain ⟨_, out, _⟩ := (logged _ _).mp mem
      change o = some q at out
      exact (receipt_iff ..).mpr ⟨rfl, b, by simp [out]⟩

/-- Even a failed generation is charged. It grants no exception. -/
theorem failure (b : Input) (t : D.Side) (failed : none ∈ (issue S c b).support)
    (a : D.Program) (cap : Cost)
    (paid : ((game S c D).runCost a (fromCall S c b t none)).fits cap) :
    (game S c D).history (fromCall S c b t none) = [] ∧ 1 ≤ cap.provingQueries := by
  rw [received S c t failed] at paid ⊢
  constructor
  · apply List.eq_nil_iff_forall_not_mem.mpr
    intro q
    simp [game, logged]
  · let z : Item S c D.Side := ⟨none, t, true, fun _ => ⟨b, failed⟩⟩
    change (charge z (D.setupWork none t) (D.runWork a none t)).fits _ at paid
    have h := ((charged paid).2 rfl).1
    omega

/-- With an actual accepted reply, only the previous call changes the duty
    on this pair. Both inputs have the same public and joint laws. The
    in-budget implication goes from the credited input to its raw copy. -/
theorem same_pair (b : Input) (t : D.Side) (q : Request)
    (made : some q ∈ (issue S c b).support) (ok : Accepts S c q)
    (a : D.Program) (e : D.Extractor) (B : Budget m) :
    let h := fromCall S c b t (some q)
    let z := incoming (S := S) (c := c) (some q) t
    let E := game S c D
    q ∈ E.history h ∧ q ∉ E.history z ∧
      (InScope E B a h → InScope E B a z) ∧
      E.run a h = E.run a z ∧ E.joint a e h = E.joint a e z := by
  rw [received S c t made]
  refine ⟨?_, ?_, ?_, rfl, rfl⟩
  · simp [game, logged, ok]
  · simp [game, uncredited]
  · intro paid
    let z : Item S c D.Side := ⟨some q, t, true, fun _ => ⟨b, made⟩⟩
    change (charge z (D.setupWork (some q) t) (D.runWork a (some q) t)).fits _ at paid
    exact (charged paid).1


/-- In this restricted experiment the program just forwards a byte pair.
    Only the reader gets to propose an opening. No record, witness, marker
    or other side information is supplied to it. Encode absence as an
    empty, necessarily malformed request. -/
noncomputable def forward (R : Readers m) (reserve : Option Request → Cost) : Access m where
  Side := Unit
  Program := Unit
  Extractor := R.Code
  run _ o _ := PMF.pure ⟨o.getD ⟨[], []⟩, []⟩
  joint _ e o _ :=
    let q := o.getD ⟨[], []⟩
    (R.run e q).map (deliver ⟨q, []⟩)
  runWork _ _ _ := ⟨0, 0, 0, 0, 0, 0, 0, 0, 0⟩
  jointWork _ e o _ := R.cost e (o.getD ⟨[], []⟩)
  setupWork o _ := reserve o

/-- With the tagged byte count in `payload`, covering the largest allowed
    public input suffices to cover every accepted pair under `Format`. -/
theorem fits_all (fmt : Format S) (cap : Cost) (large : (copyCost 1048815).fits cap)
    (q : Request) (ok : Accepts S c q) : (payload (some q)).fits cap := by
  obtain ⟨st, proof⟩ := FlatRelay.prior_size fmt ok
  simp only [payload, copyCost, Cost.fits] at large ⊢
  omega

/-- A necessary condition in this particular model. The code e has to be
    fixed before choosing q. Acceptance alone never produces such code. -/
theorem public_requirement (R : Readers m) (reserve : Option Request → Cost) (B : Budget m)
    (h : KnowledgeSoundness (game S c (forward R reserve)) B .issuedOnly ε δ) :
    ∃ e, ∀ q, (payload (some q)).fits B.adversary →
      (plus (payload (some q)) (R.cost e q)).fits B.extractor ∧
      (Accepts S c q →
        (R.run e q).toOuterMeasure {x | ¬ ValidReply q.statement x} ≤ ε) := by
  obtain ⟨a, z₀, active⟩ := h.1
  obtain ⟨e, all⟩ := h.2.2 a ⟨z₀, active⟩
  refine ⟨e, ?_⟩
  intro q fits
  let z : Item S c Unit := incoming (some q) ()
  have scope : InScope (game S c (forward R reserve)) B a z := by
    change (plus (payload (some q)) ⟨0, 0, 0, 0, 0, 0, 0, 0, 0⟩).fits B.adversary
    exact fits
  obtain ⟨paid, _, bound⟩ := all z scope
  refine ⟨paid, ?_⟩
  intro ok
  change ((R.run e q).map (deliver ⟨q, []⟩)).toOuterMeasure _ ≤ ε at bound
  rw [PMF.toOuterMeasure_map_apply] at bound
  apply le_trans _ bound
  apply (R.run e q).toOuterMeasure.mono
  intro x miss
  refine ⟨ok, ?_, fun opened => miss ((FlatRelay.read_iff ..).mp opened)⟩
  change q ∉ log z
  unfold z
  rw [uncredited]
  simp


/-- If the budget admits every well-sized input to this byte-only
    forwarder, the same reader must open every accepted pair up to ε.
    This is an implication from a knowledge claim, not a construction. -/
theorem all_accepted (R : Readers m) (reserve : Option Request → Cost) (B : Budget m)
    (fmt : Format S) (large : (copyCost 1048815).fits B.adversary)
    (h : KnowledgeSoundness (game S c (forward R reserve)) B .issuedOnly ε δ) :
    ∃ e, ∀ q, Accepts S c q →
      (plus (payload (some q)) (R.cost e q)).fits B.extractor ∧
      (R.run e q).toOuterMeasure {x | ¬ ValidReply q.statement x} ≤ ε := by
  obtain ⟨e, works⟩ := public_requirement S c R reserve B h
  refine ⟨e, ?_⟩
  intro q ok
  obtain ⟨paid, bound⟩ := works q (fits_all S c fmt _ large q ok)
  exact ⟨paid, bound ok⟩

/-- The earlier service-only example lacks the needed uncredited input.
    Findings for that model and this one therefore have different premises. -/
theorem service_only (s : Example.Success) (cost extra : Cost) (B : Budget m)
    (active : cost.fits B.adversary) :
    ¬ CopiesInScope (Example.relay m s .service cost extra) B := by
  intro copies
  obtain ⟨z, _, empty, _⟩ := copies () () active
  change [s.output] = [] at empty
  contradiction

end Inbox

end FlatIssued
