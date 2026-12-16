import Std

/-!
One-sided validity algebra for the additive retention model. A false Invalid
verdict erases to Unknown; a sound Valid verdict and every non-status field are
preserved. These are unbounded local lemmas, NOT a complete simulation between
Quint models, a combined invariant proof, or a Rust refinement theorem.

The erasure depends on semantic validity, so it is a mathematical projection,
not an algorithm that can recover the truth of an unavailable validation result.
-/
namespace RetentionPermissiveOracle

inductive Verdict where
  | unknown
  | valid
  | invalid
  deriving DecidableEq, Repr

def oneSided (truth : Bool) (s : Verdict) : Prop :=
  s = .valid → truth = true

def twoSided (truth : Bool) (s : Verdict) : Prop :=
  (s = .valid → truth = true) ∧ (s = .invalid → truth = false)

def erase (truth : Bool) (s : Verdict) : Verdict :=
  match s with
  | .invalid => if truth then .unknown else .invalid
  | other => other

theorem erase_valid_iff (truth : Bool) (s : Verdict) :
    erase truth s = .valid ↔ s = .valid := by
  cases truth <;> cases s <;> simp [erase]

theorem erase_idempotent (truth : Bool) (s : Verdict) :
    erase truth (erase truth s) = erase truth s := by
  cases truth <;> cases s <;> rfl

theorem erasure_satisfies_strong_oracle (truth : Bool) (s : Verdict)
    (h : oneSided truth s) : twoSided truth (erase truth s) := by
  cases truth <;> cases s <;> simp_all [oneSided, twoSided, erase]

theorem two_sided_is_included (truth : Bool) (s : Verdict)
    (h : twoSided truth s) : oneSided truth s := h.1

theorem strong_verdict_unchanged (truth : Bool) (s : Verdict)
    (h : twoSided truth s) : erase truth s = s := by
  cases truth <;> cases s <;> simp_all [twoSided, erase]

-- #521: only Valid latches; a no may be asked again and become Valid. (The
-- Quint guard also rejects an Unknown answer; that conjunct is not erased
-- and is not part of this latch lemma.)
def latchAllows (old requested : Verdict) : Prop :=
  old ≠ .valid ∨ requested = .valid

theorem callback_guard_preserved (truth : Bool) (old requested : Verdict)
    (h : latchAllows old requested) :
    latchAllows (erase truth old) (erase truth requested) := by
  cases truth <;> cases old <;> cases requested <;> simp_all [latchAllows, erase]

-- Payload stands for all unchanged identity/generation/header/body fields.
structure Body (Value Payload : Type) where
  value : Value
  payload : Payload
  status : Verdict

variable {Value Payload Slot Metadata : Type}

def eraseBody (truth : Value → Bool) (b : Body Value Payload) : Body Value Payload :=
  { b with status := erase (truth b.value) b.status }

theorem eraseBody_identity (truth : Value → Bool) (b : Body Value Payload) :
    (eraseBody truth b).value = b.value ∧
    (eraseBody truth b).payload = b.payload := ⟨rfl, rfl⟩

theorem body_valid_guard_preserved (truth : Value → Bool) (b : Body Value Payload) :
    (eraseBody truth b).status = .valid ↔ b.status = .valid :=
  erase_valid_iff (truth b.value) b.status

def setStatus (b : Body Value Payload) (s : Verdict) : Body Value Payload :=
  { b with status := s }

theorem callback_update_commutes (truth : Value → Bool)
    (b : Body Value Payload) (s : Verdict) :
    eraseBody truth (setStatus b s) =
      setStatus (eraseBody truth b) (erase (truth b.value) s) := rfl

-- selected represents an already established same-ID retained reference.
-- It does not grant permission to replace a header, certificate or acquisition.
def resolve (selected : Bool) (s : Verdict) (b : Body Value Payload) : Body Value Payload :=
  if selected ∧ s = .valid then setStatus b .valid else b

theorem resolve_commutes (truth : Value → Bool) (selected : Bool)
    (s : Verdict) (b : Body Value Payload) :
    eraseBody truth (resolve selected s b) =
      resolve selected (erase (truth b.value) s) (eraseBody truth b) := by
  cases selected <;> cases s <;>
    cases h : truth b.value <;>
    simp [resolve, eraseBody, setStatus, erase, h]

structure Image (Slot Value Payload Metadata : Type) where
  metadata : Metadata
  bodies : Slot → Body Value Payload

def eraseImage (truth : Value → Bool) (x : Image Slot Value Payload Metadata) :
    Image Slot Value Payload Metadata :=
  ⟨x.metadata, fun i => eraseBody truth (x.bodies i)⟩

theorem metadata_unchanged (truth : Value → Bool) (x : Image Slot Value Payload Metadata) :
    (eraseImage truth x).metadata = x.metadata := rfl

-- This concerns the existing equality fence, not arbitrary storage correctness.
theorem publication_fence_preserved (truth : Value → Bool)
    (work saved : Image Slot Value Payload Metadata) (h : work = saved) :
    eraseImage truth work = eraseImage truth saved := congrArg (eraseImage truth) h

theorem false_negative_is_genuinely_added :
    oneSided true .invalid ∧ ¬ twoSided true .invalid := by
  simp [oneSided, twoSided]

theorem invalid_body_cannot_get_valid : ¬ oneSided false .valid := by
  simp [oneSided]

theorem repaired_valid_is_not_erased : erase true .valid = .valid := rfl

#print axioms erase_valid_iff
#print axioms erase_idempotent
#print axioms erasure_satisfies_strong_oracle
#print axioms two_sided_is_included
#print axioms strong_verdict_unchanged
#print axioms callback_guard_preserved
#print axioms eraseBody_identity
#print axioms body_valid_guard_preserved
#print axioms callback_update_commutes
#print axioms resolve_commutes
#print axioms metadata_unchanged
#print axioms publication_fence_preserved
#print axioms false_negative_is_genuinely_added
#print axioms invalid_body_cannot_get_valid
#print axioms repaired_valid_is_not_erased

end RetentionPermissiveOracle
