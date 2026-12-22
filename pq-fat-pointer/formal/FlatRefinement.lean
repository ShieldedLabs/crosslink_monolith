module

public import FlatContract

/-!
# Byte-level implementation obligations

The mathematical decision, portable implementation and accelerated
implementation have separate obligations. Errors and nontermination are
explicit and can never count as an answer. A claim concerns buffers already
owned by the caller. File I/O, host process failure and admission of the
caller configuration are separate trust boundaries.
-/

@[expose] public section
namespace FlatContract
open FlatSpec
open scoped ENNReal

inductive Outcome where
  | answer (accepted : Bool)
  | fault
  | diverged
deriving DecidableEq

abbrev Verifier := Config → Request → Outcome

/-- The maximal slice length for this interface is an external platform
    parameter. Its initial target is isize::MAX on 64-bit Rust. Small and
    oversized proofs alike are in scope. -/
def Fits (maxSlice : Nat) (r : Request) : Prop :=
  r.statement.length ≤ maxSlice ∧ r.proof.length ≤ maxSlice

def slice64 : Nat := 2^63 - 1

variable (S : System)

/-- For every representable pair of byte strings the implementation
    terminates with a Boolean and agrees in both directions. An unsupported
    configuration is an ordinary rejection. -/
def Refines (maxSlice : Nat) (run : Verifier) : Prop :=
  ∀ c r, Fits maxSlice r →
    ∃ b, run c r = .answer b ∧ (b = true ↔ Accepts S c r)

/-- Independent of the Boolean result. For the production path a separate
    trace semantics must account for input-dependent work. Merely returning
    false after allocating a large proof does not discharge this obligation. -/
structure Resources where
  statementBytesRead : Nat
  proofBytesRead : Nat
  peakScratchBytes : Nat
  steps : Nat

/-- Reading the two slice lengths uses no buffer data. The rejection cost
    bounds are fixed for the implementation, uniformly over the inputs.
    The caller supplies a prevalidated, already loaded configuration. -/
def RejectsEarly (maxSlice scratch steps : Nat)
    (cost : Config → Request → Resources) : Prop :=
  ∀ c r, Fits maxSlice r → S.enabled c →
    (r.statement.length ≠ 238 ∨ S.limit c < r.proof.length) →
      (cost c r).statementBytesRead = 0 ∧ (cost c r).proofBytesRead = 0 ∧
      (cost c r).peakScratchBytes ≤ scratch ∧ (cost c r).steps ≤ steps

variable {n : Nat} {run ref : Verifier} {c : Config} {r : Request}

theorem Refines.accepts (h : Refines S n run) (size : Fits n r) :
    run c r = .answer true ↔ Accepts S c r := by
  obtain ⟨b, answer, correct⟩ := h c r size
  rw [answer, Outcome.answer.injEq, correct]

theorem Refines.rejects (h : Refines S n run) (size : Fits n r) :
    run c r = .answer false ↔ ¬ Accepts S c r := by
  obtain ⟨b, answer, correct⟩ := h c r size
  rw [answer, Outcome.answer.injEq, ← correct]
  cases b <;> decide

theorem Refines.total (h : Refines S n run) (size : Fits n r) :
    run c r ≠ .fault ∧ run c r ≠ .diverged := by
  obtain ⟨_, answer, _⟩ := h c r size
  simp [answer]

theorem Refines.agree (a : Refines S n run) (b : Refines S n ref) (size : Fits n r) :
    run c r = ref c r := by
  obtain ⟨x, hx, xc⟩ := a c r size
  obtain ⟨y, hy, yc⟩ := b c r size
  rw [hx, hy, Outcome.answer.injEq]
  exact Bool.eq_iff_iff.mpr (xc.trans yc.symm)

theorem Refines.restrict {m : Nat} (h : Refines S n run) (le : m ≤ n) :
    Refines S m run :=
  fun c r size => h c r ⟨size.1.trans le, size.2.trans le⟩

/-- The accelerated implementation may use a refinement proof against the
    portable implementation, conditional on the exact build and target. -/
theorem Refines.transport (h : Refines S n run)
    (eq : ∀ cfg req, Fits n req → ref cfg req = run cfg req) : Refines S n ref := by
  intro cfg req fit
  rw [eq cfg req fit]
  exact h cfg req fit

theorem Refines.rejects_size (h : Refines S n run) (size : Fits n r)
    (bad : r.statement.length ≠ 238 ∨ S.limit c < r.proof.length) : run c r = .answer false :=
  (h.rejects S size).mpr (FlatContract.rejects_size S c bad)

theorem Fits.of_acceptance (format : Format S) (h : Accepts S c r) :
    Fits slice64 r := by
  have := ((format.bounded c h.1).2)
  have := h.2.2.1
  have := h.2.1
  unfold Fits slice64
  omega

/-- An honest success is accepted by any implementation meeting the
    contract. The proof is conditional on a real completeness theorem. -/
theorem Complete.implemented {error : ℝ≥0∞} (h : Complete S c error)
    (fmt : Format S) (implementation : Refines S slice64 run)
    {s : Statement} {w : Witness s} (ok : ValidFatPointer s w) :
    ∃ p, some p ∈ (proveBytes S c s w).support ∧ run c ⟨s.encode, p⟩ = .answer true := by
  obtain ⟨p, supported, accepted⟩ := h.generates S c ok
  exact ⟨p, supported, (implementation.accepts S (Fits.of_acceptance S fmt accepted)).mpr accepted⟩

end FlatContract
