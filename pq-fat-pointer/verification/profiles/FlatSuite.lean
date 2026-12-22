module

public import FlatContract

/-!
# One flat vote under a caller-selected signature suite

The statement, vote identity, key binding, ordered roster tree and stake
policy are shared. Only the widths and the signature predicate vary here.
A mathematical suite is an input to a relation. Constructing one grants no
permission to use it in a deployment.
-/

@[expose] public section
namespace FlatSuite
open FlatSpec

structure Suite where
  keyBytes : Nat
  signatureBytes : Nat
  verify : Octets keyBytes → Digest → Octets signatureBytes → Prop

structure Row (p : Suite) where
  key : Octets p.keyBytes
  stake : Unsigned 4

structure Evidence (p : Suite) (s : Statement) where
  roster : Fin s.seats.val → Row p
  signatureAt : Fin s.seats.val → Option (Octets p.signatureBytes)

variable {p : Suite} {s : Statement}

/-- The wire row uses four stake bytes. The leaf commits to eight. -/
def rowWire (p : Suite) : Row p ≃ Octets (p.keyBytes + 4) :=
  let layout := fields (octets p.keyBytes) (unsigned 4)
  { toFun m := layout (m.key, m.stake)
    invFun b := let (key, stake) := layout.symm b; ⟨key, stake⟩
    left_inv m := by simp
    right_inv b := by simp }

def leaf (r : Row p) : Digest :=
  ⟨ApplicationHash.derive leafDomain (r.key.val ++ littleEndian 8 r.stake.val),
    ApplicationHash.derive_length ..⟩

def subtree {n : Nat} (r : Fin n → Row p) : Nat → Nat → Digest
  | 0, start => if h : start < n then leaf (r ⟨start, h⟩) else padding
  | d+1, start => branch (subtree r d start) (subtree r d (start + 2^d))

def root {n : Nat} (r : Fin n → Row p) : Digest :=
  subtree r (Nat.clog 2 n) 0

def message (v : Vote) {n : Nat} (key : Octets n) : Digest :=
  ⟨ApplicationHash.keyed v.identity.val key.val, ApplicationHash.keyed_length ..⟩

def Slot (w : Evidence p s) (i : Fin s.seats.val) : Prop :=
  match w.signatureAt i with
  | none => s.selected i.val = false
  | some σ =>
    let k := (w.roster i).key
    s.selected i.val = true ∧ p.verify k (message s.vote k) σ

/-- All roster members contribute to the denominator. A signature must
    be supplied exactly at each selected position and verify there. -/
structure Valid (w : Evidence p s) : Prop where
  header : FlatContract.ValidHeader s
  positive : ∀ i, 0 < (w.roster i).stake.val
  distinct : Function.Injective fun i => (w.roster i).key
  quorum : 2 * (∑ i, (w.roster i).stake.val) < 3 * (∑ i ∈ s.signers, (w.roster i).stake.val)
  commitment : root w.roster = s.rosterRoot
  signatures : ∀ i, Slot w i

def TrueBytes (p : Suite) (st : Bytes) : Prop :=
  ∃ (t : Statement) (w : Evidence p t), st = t.encode ∧ Valid w

variable {w : Evidence p s}

theorem Valid.selected_iff (h : Valid w) (i : Fin s.seats.val) :
    i ∈ s.signers ↔ (w.signatureAt i).isSome = true := by
  have ok := h.signatures i
  unfold Slot at ok
  cases e : w.signatureAt i <;> rw [e] at ok
  · simp [Statement.signers, show s.selected i.val = false from ok]
  · simp [Statement.signers, ok.1]

theorem Valid.signed (h : Valid w) (i : Fin s.seats.val) (hi : i ∈ s.signers) :
    ∃ σ, w.signatureAt i = some σ ∧
      p.verify (w.roster i).key (message s.vote (w.roster i).key) σ := by
  have ok := h.signatures i
  have present := (h.selected_iff i).mp hi
  unfold Slot at ok
  cases e : w.signatureAt i <;> rw [e] at ok present
  · contradiction
  · exact ⟨_, rfl, ok.2⟩

theorem Valid.eligible (h : Valid w) : FlatContract.Eligible s := by
  refine ⟨h.header, ?_⟩
  by_contra none
  have q := h.quorum
  simp [Finset.not_nonempty_iff_eq_empty.mp none] at q

end FlatSuite
