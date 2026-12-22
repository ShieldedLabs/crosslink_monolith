module

public import FlatIssuedTransfer

/-!
# M3-08. A public-only relay, with identical bytes in three settings

A one-call example, conditional on an accepted result from the proposed
deterministic generator. The forwarder has just one input and no way to
supply an opening. This deliberately small experiment explains the rule.
It does not cover a general prover, establish a resource bound, or prove
that an honest run succeeds on every input.
-/

@[expose] public section
namespace FlatIssued.Example
open FlatSpec FlatContract FlatOrigin FlatProtocol
open scoped ENNReal

inductive Path where
  | service
  | privateCall
  | inbox
deriving DecidableEq

/-- The actual service input and result are fixed before forwarding. -/
structure Success where
  input : Input
  output : Request
  made : some output ∈ (issue candidate cfg input).support
  ok : Accepts candidate cfg output

variable (m : Model) (s : Success) (path : Path)

def event : FlatOrigin.Event :=
  match path with
  | .service => .call .managed s.input (some s.output)
  | .privateCall => .call .outside s.input (some s.output)
  | .inbox => .imported s.output

noncomputable def client : Client m where
  Code := Unit
  Aux := Unit
  State := Unit
  start _ _ := ()
  act _ _ := PMF.pure (match path with
    | .service => .request .managed s.input (fun _ => ())
    | .privateCall => .request .outside s.input (fun _ => ())
    | .inbox => .receive s.output ())

/-- Symbolic costs for the whole run and the joint run. No hidden input
    is passed to the forwarder. The only extractor always returns none. -/
noncomputable abbrev relay (cost joint : Cost) : Experiment m candidate cfg where
  Program := Unit
  Auxiliary := Unit
  Extractor := Unit
  history _ := if path = .service then [s.output] else []
  issued := by
    intro _ q mem
    split at mem
    · obtain rfl := List.mem_singleton.mp mem
      exact (produced s.made).2.2 s.ok
    · cases mem
  run _ _ := PMF.pure ⟨s.output, []⟩
  runCost _ _ := cost
  joint _ _ _ := PMF.pure ⟨⟨s.output, []⟩, none⟩
  jointCost _ _ _ := joint

variable (cost joint : Cost)

noncomputable abbrev setup : Setup (relay m s path cost joint) where
  Seed := Unit
  client := client m s path
  code _ := ()
  initial _ := ()
  steps _ := 1
  attach _ _ _ := PMF.pure ()

theorem draw (i : (setup m s path cost joint).Seed) :
    (setup m s path cost joint).draw i = PMF.pure ([event s path], ()) := by
  have deterministic := candidate_run s.made
  cases path <;> simp only [Setup.draw, Setup.before, setup, history, client, paths, step,
    PMF.pure_bind, PMF.pure_map, deterministic, event]

theorem faithful : (setup m s path cost joint).Faithful := by
  constructor
  · intro z
    refine ⟨(), [event s path], ?_⟩
    rw [draw]
    exact (PMF.mem_support_pure_iff ..).mpr rfl
  · intro i es z ran q hit
    rw [draw] at ran
    have eq : es = [event s path] := congrArg Prod.fst ((PMF.mem_support_pure_iff ..).mp ran)
    rw [eq]
    change q ∈ (if path = .service then [s.output] else []) at hit
    split at hit
    · rename_i h
      subst path
      obtain rfl := List.mem_singleton.mp hit
      exact (receipt_iff ..).mpr ⟨rfl, s.input, List.mem_singleton.mpr rfl⟩
    · cases hit

/-- The public prelude looks identical and exactly the same public bytes
    are forwarded regardless of which source is actually used. -/
theorem public_same (i : (setup m s path cost joint).Seed) :
    ((setup m s path cost joint).before i).map (List.map publicEvent) =
      PMF.pure [.received (some s.output)] ∧
    (relay m s path cost joint).run () () = PMF.pure ⟨s.output, []⟩ := by
  refine ⟨?_, rfl⟩
  rw [← Setup.original, draw, PMF.pure_map, PMF.pure_map]
  cases path <;> rfl

/-- For these fixed public bytes, a program that never supplies an opening
    meets the knowledge test exactly in the credited service case.
    A private run of the same algorithm and a bare import both fail it. -/
theorem rule (B : Budget m) (fits : cost.fits B.adversary) (paid : joint.fits B.extractor)
    {ε δ : ℝ≥0∞} (small : ε + δ < 1) (policy : ReplayRule) :
    KnowledgeSoundness (relay m s path cost joint) B policy ε δ ↔
      policy = .issuedOnly ∧ path = .service := by
  let E := relay m s path cost joint
  have active : ∃ z, InScope E B () z := ⟨(), fits⟩
  have hit : Prior E policy () s.output ↔ policy = .issuedOnly ∧ path = .service := by
    cases policy <;> cases path <;> simp [Prior, E]
  constructor
  · intro h
    obtain ⟨e, all⟩ := h.2.2 () active
    obtain ⟨_, _, bound⟩ := all () fits
    apply hit.mp
    by_contra miss
    have one : (E.joint () e ()).toOuterMeasure {x | ExtractionFailure E policy () x} = 1 := by
      apply (PMF.toOuterMeasure_apply_eq_one_iff ..).mpr
      intro x seen
      have eq : x = (⟨⟨s.output, []⟩, none⟩ : Joint) :=
        (PMF.mem_support_pure_iff ..).mp seen
      subst x
      exact ⟨s.ok, miss, by simp [Opens]⟩
    exact (not_lt.mpr (one.symm.le.trans (bound.trans le_self_add))) small
  · intro credit
    refine ⟨⟨(), active⟩, small, ?_⟩
    intro a _
    refine ⟨(), ?_⟩
    intro z _
    refine ⟨paid, ?_, ?_⟩
    · change Close (PMF.pure _) ((PMF.pure _).map Joint.publicOutput) δ
      rw [PMF.pure_map]
      exact FlatRelay.close_same _ _
    · have zero : (E.joint a () z).toOuterMeasure {x | ExtractionFailure E policy z x} = 0 := by
        apply (PMF.toOuterMeasure_apply_eq_zero_iff ..).mpr
        apply Set.disjoint_left.mpr
        intro x seen fail
        have eq : x = (⟨⟨s.output, []⟩, none⟩ : Joint) :=
          (PMF.mem_support_pure_iff ..).mp seen
        subst x
        exact fail.2.1 (hit.mpr credit)
      exact zero.le.trans zero_le

end FlatIssued.Example
