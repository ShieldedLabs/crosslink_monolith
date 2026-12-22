module

public import FlatApplication
public import Mathlib.Probability.ProbabilityMassFunction.Constructions

/-!
# Proposed public contract for a single flat certificate

This file specifies obligations. It does not choose a proof protocol or
supply an implementation. In particular, `System` is a parameter throughout.
The three applications of the contract are the honest prover, a reference
verifier and the portable production verifier. No recursive certificate
passes through this interface as a verified parent.
-/

@[expose] public section
namespace FlatContract
open FlatSpec
open scoped ENNReal

/-- The caller fixes the entire parameter encoding, protocol version and
    profile before verification. No data in a proof may enable a new profile. -/
structure Config where
  version : Nat
  profile : Nat
  parameters : Bytes
deriving DecidableEq

/-- The public input to the byte-level verifier. The two buffers have
    different roles. Oversized data and malformed bytes are in scope. -/
structure Request where
  statement : Bytes
  proof : Bytes

/-- Validation independent of the roster and proof contents. -/
def ValidHeader (s : Statement) : Prop :=
  s.vote.wellFormed ∧ 1 ≤ s.seats.val ∧ s.seats.val ≤ 1024 ∧
  ∀ i < 1024, s.selected i = true → i < s.seats.val

theorem header_of_valid {s : Statement} {w : Witness s} (h : ValidFatPointer s w) :
    ValidHeader s :=
  ⟨h.admission.vote, h.admission.size.1, h.admission.size.2, h.admission.highBits⟩

/-- Nonempty participation is necessary independently of all unknown
    stakes. Make rejection structural, outside any soundness error. -/
def Eligible (s : Statement) : Prop := ValidHeader s ∧ s.signers.Nonempty

theorem eligible_of_valid {s : Statement} {w : Witness s} (h : ValidFatPointer s w) :
    Eligible s := ⟨header_of_valid h, h.admission.signers_nonempty⟩

/-- Truth requires the *same* public bytes, independently of proof syntax. -/
def TrueBytes (st : Bytes) : Prop :=
  ∃ s, st = Statement.encode s ∧ TrueStatement s

@[simp] theorem true_encode (s : Statement) : TrueBytes s.encode ↔ TrueStatement s := by
  simp [TrueBytes, Statement.encode_injective.eq_iff]

/-- The honest algorithm is a probability law over optional proof bodies.
    `none` records failure and retains its probability mass. The checking
    predicate sees only public inputs and the parsed certificate. The
    concrete transcript, cryptographic checks and internal randomness are
    open protocol obligations. -/
structure System where
  Body : Type
  enabled : Config → Prop
  limit : Config → Nat
  encode : Body → Bytes
  parse : Bytes → Option (Body × Bytes)
  config : Body → Config
  checks : Config → Statement → Body → Prop
  generate : (c : Config) → (s : Statement) → Witness s → PMF (Option Body)

variable (S : System) (c : Config)

/-- A profile must be usable. All complete encodings decode, and even
    partial parses account for every input byte. -/
structure Format : Prop where
  available : ∃ cfg, S.enabled cfg
  bounded : ∀ cfg, S.enabled cfg → 0 < S.limit cfg ∧ S.limit cfg ≤ 1048576
  roundtrip : ∀ b, S.parse (S.encode b) = some (b, [])
  remainder : ∀ p b rest, S.parse p = some (b, rest) → p = S.encode b ++ rest

/-- The proposed specification of acceptance, deliberately independent of
    honest generation. The statement comes from the caller. Re-encoding,
    an empty suffix and an exact configuration match are all required. -/
def Accepts (r : Request) : Prop :=
  S.enabled c ∧ r.statement.length = 238 ∧ r.proof.length ≤ S.limit c ∧
  ∃ s b, decodeStatement r.statement = some s ∧ Eligible s ∧
    S.parse r.proof = some (b, []) ∧ r.proof = S.encode b ∧ S.config b = c ∧ S.checks c s b

theorem accepts_iff (r : Request) :
    Accepts S c r ↔ S.enabled c ∧ r.proof.length ≤ S.limit c ∧
      ∃ s b, r.statement = Statement.encode s ∧ Eligible s ∧
        S.parse r.proof = some (b, []) ∧ r.proof = S.encode b ∧ S.config b = c ∧ S.checks c s b := by
  unfold Accepts
  simp only [decode_iff]
  constructor
  · exact fun h => ⟨h.1, h.2.2⟩
  · rintro ⟨on, len, s, b, e, h⟩
    exact ⟨on, e ▸ s.encode_length, len, s, b, e, h⟩

theorem accepts_header {r : Request} (h : Accepts S c r) :
    ∃! s : Statement, r.statement = s.encode ∧ Eligible s := by
  obtain ⟨_, _, s, _, e, ok, _⟩ := (accepts_iff ..).mp h
  exact ⟨s, ⟨e, ok⟩, fun _ h' => Statement.encode_injective (h'.1.symm.trans e)⟩

theorem rejects_ineligible {r : Request} {s : Statement} (bytes : r.statement = s.encode)
    (bad : ¬ Eligible s) : ¬ Accepts S c r := by
  intro accepted
  obtain ⟨t, ⟨same, valid⟩, _⟩ := accepts_header S c accepted
  exact bad ((Statement.encode_injective (same.symm.trans bytes)) ▸ valid)

theorem rejects_empty {r : Request} {s : Statement} (bytes : r.statement = s.encode)
    (empty : s.signers = ∅) : ¬ Accepts S c r :=
  rejects_ineligible S c bytes (fun ok => ok.2.ne_empty empty)

theorem rejects_disabled {r : Request} (off : ¬ S.enabled c) : ¬ Accepts S c r :=
  fun h => off h.1

theorem rejects_size {r : Request}
    (bad : r.statement.length ≠ 238 ∨ S.limit c < r.proof.length) : ¬ Accepts S c r :=
  fun h => bad.elim (fun e => e h.2.1) (fun lt => Nat.not_lt_of_ge h.2.2.1 lt)

theorem rejects_remainder {r : Request} {b : S.Body} {rest : Bytes}
    (partialParse : S.parse r.proof = some (b, rest)) (trailing : rest ≠ []) :
    ¬ Accepts S c r := by
  rintro ⟨_, _, _, _, _, _, _, consumed, _⟩
  exact trailing (congrArg Prod.snd (Option.some.inj (partialParse.symm.trans consumed)))

/-- Configurations cannot be substituted, even across different statements.
    The proof bytes determine the version, profile and parameter string. -/
theorem same_config {d : Config} {r t : Request} (same : r.proof = t.proof)
    (hr : Accepts S c r) (ht : Accepts S d t) : c = d := by
  obtain ⟨_, _, _, _, b, _, _, pb, _, cb, _⟩ := hr
  obtain ⟨_, _, _, _, a, _, _, pa, _, ca, _⟩ := ht
  rw [same, pa] at pb
  have e : a = b := congrArg Prod.fst (Option.some.inj pb)
  exact cb.symm.trans ((congrArg S.config e.symm).trans ca)

theorem Format.encode_injective (h : Format S) : Function.Injective S.encode := by
  intro a b same
  have e := h.roundtrip a
  rw [same, h.roundtrip] at e
  exact (congrArg Prod.fst (Option.some.inj e)).symm

/-- The raw bytes returned to an honest caller, retaining all failure mass. -/
noncomputable def proveBytes (s : Statement) (w : Witness s) : PMF (Option Bytes) :=
  (S.generate c s w).map (Option.map S.encode)

def Successful (s : Statement) : Option Bytes → Prop
  | none => False
  | some p => Accepts S c ⟨s.encode, p⟩

/-- A single error budget covers both failure to generate and generation
    of a rejected certificate. It is fixed independently of the witness. -/
def Complete (error : ℝ≥0∞) : Prop :=
  error < 1 ∧ ∀ (s : Statement) (w : Witness s), ValidFatPointer s w →
    (proveBytes S c s w).toOuterMeasure {x | ¬ Successful S c s x} ≤ error

/-- With any nontrivial completeness bound, every valid witness gives a
    successful output of positive probability. An always-failing prover
    cannot meet this contract on an inhabited relation. -/
theorem Complete.generates {error : ℝ≥0∞} (h : Complete S c error)
    {s : Statement} {w : Witness s} (hw : ValidFatPointer s w) :
    ∃ p, some p ∈ (proveBytes S c s w).support ∧ Accepts S c ⟨s.encode, p⟩ := by
  by_contra missing
  have mass : (proveBytes S c s w).toOuterMeasure {x | ¬ Successful S c s x} = 1 := by
    apply (PMF.toOuterMeasure_apply_eq_one_iff ..).mpr
    intro x hx success
    cases x with
    | none => exact success
    | some p => exact missing ⟨p, hx, success⟩
  exact (ne_of_lt ((h.2 _ _ hw).trans_lt h.1)) mass

theorem perfect_iff :
    Complete S c 0 ↔ ∀ (s : Statement) (w : Witness s), ValidFatPointer s w →
      ∀ x ∈ (proveBytes S c s w).support, Successful S c s x := by
  constructor
  · intro h s w ok x hx
    have zero := nonpos_iff_eq_zero.mp (h.2 s w ok)
    have disjoint := (PMF.toOuterMeasure_apply_eq_zero_iff ..).mp zero
    exact Classical.byContradiction (Set.disjoint_left.mp disjoint hx)
  · intro h
    refine ⟨zero_lt_one, fun s w ok => le_of_eq ?_⟩
    apply (PMF.toOuterMeasure_apply_eq_zero_iff ..).mpr
    exact Set.disjoint_left.mpr fun _ hx bad => bad (h s w ok _ hx)

end FlatContract
