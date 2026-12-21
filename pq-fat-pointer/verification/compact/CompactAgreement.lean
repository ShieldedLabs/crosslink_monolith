module

public import CompactDriver

/-!
Adapter for FlatContract.Verifier. A nonrepresentable configuration or
buffer is rejected before conversion. All inputs that would be accepted
fit even the smaller machine word. The machine theorem itself is on
arbitrary Aeneas values, independently of this list conversion.
-/

@[expose] public section
namespace Compact.Portable
open Aeneas Aeneas.Std Aeneas.Std.WP RustPilot
open FlatSpec FlatContract FlatProtocol

variable {K T : Type} {k : RustRoster.Kernel K T} {rel : T → List Event → Prop}

def observe (m : Result Bool) : Outcome :=
  match m.match with
  | .ok b => .answer b
  | .vis .. => .fault
  | .div => .diverged

theorem observed {m : Result Bool} {b : Bool} (h : m ⦃ x => x = b ⦄) :
    observe m = .answer b := by
  cases m using Result.cases with
  | ret x => simp [observe, (spec_ok x).mp h]
  | vis e cont => simp at h
  | div => simp at h

abbrev fitsWord (n : Nat) : Prop := n ≤ Usize.max

def Encodable (c : Config) (r : Request) : Prop :=
  fitsWord c.version ∧ fitsWord c.profile ∧ fitsWord c.parameters.length ∧
  fitsWord r.statement.length ∧ fitsWord r.proof.length

instance (c : Config) (r : Request) : Decidable (Encodable c r) := by
  unfold Encodable fitsWord
  infer_instance

theorem encodable {c : Config} {r : Request} (h : Accepts candidate c r) : Encodable c r := by
  have e : c = cfg := h.1
  have s := h.2.1
  have p : r.proof.length ≤ 1048576 := h.2.2.1
  subst c
  have bound : 1048576 ≤ Usize.max := by scalar_tac
  change 4 ≤ Usize.max ∧ 1 ≤ Usize.max ∧ 4 ≤ Usize.max ∧
    r.statement.length ≤ Usize.max ∧ r.proof.length ≤ Usize.max
  omega

def machine (n : Nat) (h : fitsWord n) : Usize :=
  UScalar.ofNatCore n (by
    unfold fitsWord at h
    rw [Usize.max, Usize.numBits] at h
    have pos : 0 < 2 ^ UScalarTy.Usize.numBits := by positivity
    omega)

@[simp] theorem machine_val (n : Nat) (h : fitsWord n) : (machine n h).val = n := rfl

def run (backend : RustRoster.Kernel K T) : Verifier := fun c r =>
  if h : Encodable c r then
    observe (RustRoster.verify backend
      (machine c.version h.1) (machine c.profile h.2.1)
      (packedSlice c.parameters h.2.2.1)
      (packedSlice r.statement h.2.2.2.1)
      (packedSlice r.proof h.2.2.2.2))
  else .answer false

/-- All configurations and lists, including malformed and ill-sized inputs.
    If the machine cannot represent a value, it cannot be an acceptance. -/
theorem agreement (laws : Laws k rel) (c : Config) (r : Request) :
    run k c r = reference c r := by
  unfold run reference
  split
  · rename_i h
    simp only [packed_eq]
    apply observed
    apply spec_mono (driver laws ..)
    intro b eq
    simpa [config] using eq
  · rename_i bad
    have rejected : verify c r ≠ true := fun hit => bad (encodable ((verify_iff Honest.emit c r).mp hit))
    simp [Bool.eq_false_iff.mpr rejected]

theorem portable_refines (laws : Laws k rel) (n : Nat) :
    Refines candidate n (run k) :=
  fun c r _ => ⟨_, agreement laws c r, verify_iff Honest.emit c r⟩

/-- Unconditional correspondence for the extracted Rust driver with the
    executable Lean cryptographic backend. This claim does not extend to
    Rust implementations of the backend until their laws are proved. -/
theorem mixed_refines : Refines candidate slice64 (run leanKernel) :=
  portable_refines lean_laws _

theorem mixed_agreement (c : Config) (r : Request) :
    run leanKernel c r = reference c r :=
  agreement lean_laws c r

end Compact.Portable
