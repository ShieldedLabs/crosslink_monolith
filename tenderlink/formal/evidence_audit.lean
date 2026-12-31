import Std

/-!
Small evidence-admission bridge lemmas, not a Rust refinement proof.

`History` is authenticated semantic history, including records discarded locally.
The caller must establish that accepted Rust records map to it, that row columns
are typed/aligned, and that actual weight tests implement the upward-closed Q.
No agreement, non-equivocation, cryptography, or storage-reachability assumption
is smuggled into the row-update lemmas. In particular they allow ANY authenticated
replacement; packet-support and own-column policies are stricter source rules.
-/
namespace TenderlinkEvidenceAudit

inductive Kind where
  | enter | prevote | precommit
  deriving DecidableEq

structure Vote (Signer Value : Type) where
  signer : Signer
  height : Nat
  round : Nat
  kind : Kind
  value : Option Value
  deriving DecidableEq

abbrev History (Signer Value : Type) := Vote Signer Value → Prop
abbrev Row (Signer Value : Type) := Signer → Option (Vote Signer Value)
abbrev Quorum (Signer : Type) := (Signer → Prop) → Prop

def UpwardClosed (Q : Quorum Signer) : Prop :=
  ∀ (A B : Signer → Prop), (∀ p, A p → B p) → Q A → Q B

def WellFormed (H : History Signer Value) (h r : Nat) (k : Kind)
    (row : Row Signer Value) : Prop :=
  ∀ p v, row p = some v →
    v.signer = p ∧ v.height = h ∧ v.round = r ∧ v.kind = k ∧ H v

def RowNames (row : Row Signer Value) (value : Option Value) (p : Signer) : Prop :=
  ∃ v, row p = some v ∧ v.value = value

def Certificate (Q : Quorum Signer) (H : History Signer Value)
    (h r : Nat) (k : Kind) (value : Option Value) : Prop :=
  Q (fun p => H ⟨p, h, r, k, value⟩)

def put [DecidableEq Signer] (row : Row Signer Value) (p : Signer)
    (v : Vote Signer Value) : Row Signer Value :=
  fun q => if q = p then some v else row q

theorem empty_wellFormed (H : History Signer Value) (h r : Nat) (k : Kind) :
    WellFormed H h r k (fun _ => none) := by
  intro p v hv
  cases hv

/-- Stronger than the Rust merge policy: even an arbitrary replacement preserves
    provenance if the new record is authenticated and correctly indexed/typed. -/
theorem put_wellFormed [DecidableEq Signer]
    {H : History Signer Value} {h r : Nat} {k : Kind}
    {row : Row Signer Value} {p : Signer} {v : Vote Signer Value}
    (old : WellFormed H h r k row)
    (fresh : v.signer = p ∧ v.height = h ∧ v.round = r ∧ v.kind = k ∧ H v) :
    WellFormed H h r k (put row p v) := by
  intro q w hw
  by_cases eq : q = p
  · subst q
    have same : v = w := Option.some.inj (by simpa [put] using hw)
    subst w
    exact fresh
  · exact old q w (by simpa [put, eq] using hw)

/-- Forgetting rows is safe for provenance; it cannot erase authenticated history. -/
theorem prune_wellFormed
    {H : History Signer Value} {h r : Nat} {k : Kind}
    {row next : Row Signer Value}
    (old : WellFormed H h r k row)
    (onlyDrops : ∀ p v, next p = some v → row p = some v) :
    WellFormed H h r k next := by
  intro p v hv
  exact old p v (onlyDrops p v hv)

theorem row_history_mono
    {H H' : History Signer Value} {h r : Nat} {k : Kind}
    {row : Row Signer Value}
    (growth : ∀ v, H v → H' v) (old : WellFormed H h r k row) :
    WellFormed H' h r k row := by
  intro p v hv
  obtain ⟨hs, hh, hr, hk, ha⟩ := old p v hv
  exact ⟨hs, hh, hr, hk, growth v ha⟩

/-- Column alignment supplies distinct semantic signers: one function argument
    per signer. Connecting the Rust weighted sum to Q remains a separate duty. -/
theorem row_quorum_is_historical
    {Q : Quorum Signer} {H : History Signer Value}
    {h r : Nat} {k : Kind} {value : Option Value} {row : Row Signer Value}
    (mono : UpwardClosed Q) (wf : WellFormed H h r k row)
    (q : Q (RowNames row value)) : Certificate Q H h r k value := by
  apply mono (RowNames row value) (fun p => H ⟨p, h, r, k, value⟩) ?_ q
  intro p hp
  obtain ⟨v, hv, hvalue⟩ := hp
  obtain ⟨hs, hh, hr, hk, ha⟩ := wf p v hv
  have exactVote : v = ⟨p, h, r, k, value⟩ := by
    cases v
    simp_all
  rw [exactVote] at ha
  exact ha

def PacketNames (packet : List (Vote Signer Value))
    (h r : Nat) (k : Kind) (value : Option Value) (p : Signer) : Prop :=
  (⟨p, h, r, k, value⟩ : Vote Signer Value) ∈ packet

/-- Repetition and records for other tuples do not multiply signer membership. -/
theorem packet_quorum_is_historical
    {Q : Quorum Signer} {H : History Signer Value}
    {packet : List (Vote Signer Value)} {h r : Nat} {k : Kind} {value : Option Value}
    (mono : UpwardClosed Q) (admitted : ∀ v, v ∈ packet → H v)
    (q : Q (PacketNames packet h r k value)) : Certificate Q H h r k value := by
  apply mono (PacketNames packet h r k value) (fun p => H ⟨p, h, r, k, value⟩) ?_ q
  intro p hp
  exact admitted _ hp

theorem certificate_history_mono
    {Q : Quorum Signer} {H H' : History Signer Value}
    {h r : Nat} {k : Kind} {value : Option Value}
    (mono : UpwardClosed Q) (growth : ∀ v, H v → H' v)
    (old : Certificate Q H h r k value) : Certificate Q H' h r k value := by
  exact mono _ _ (fun p hp => growth _ hp) old

structure Header (Value : Type) where
  height : Nat
  round : Nat
  validRound : Option Nat
  value : Value
  exactIdentity : Nat

/-- Header signature validity alone does not give this historical witness. -/
def Justified (Q : Quorum Signer) (H : History Signer Value)
    (header : Header Value) : Prop :=
  ∃ vr, header.validRound = some vr ∧ vr < header.round ∧
    Certificate Q H header.height vr .prevote (some header.value)

theorem justified_history_mono
    {Q : Quorum Signer} {H H' : History Signer Value} {header : Header Value}
    (mono : UpwardClosed Q) (growth : ∀ v, H v → H' v)
    (old : Justified Q H header) : Justified Q H' header := by
  obtain ⟨vr, hvr, older, cert⟩ := old
  exact ⟨vr, hvr, older, certificate_history_mono mono growth cert⟩

/-- The source's exact-header carry/reset rule plus a fresh Form-A witness is
    enough. Equality here is exact header equality, not body-ID equality. -/
theorem exact_latch_or_fresh_formA
    {Q : Quorum Signer} {H H' : History Signer Value}
    {oldHeader newHeader : Header Value} {oldFlag formA : Prop}
    (mono : UpwardClosed Q) (growth : ∀ v, H v → H' v)
    (old : oldFlag → Justified Q H oldHeader)
    (fresh : formA → Justified Q H' newHeader)
    (carry : (oldHeader = newHeader ∧ oldFlag) ∨ formA) :
    Justified Q H' newHeader := by
  rcases carry with ⟨same, flag⟩ | flag
  · subst newHeader
    exact justified_history_mono mono growth (old flag)
  · exact fresh flag

def BranchAllows (lr : Option Nat) (lv : Option Value) (header : Header Value) : Prop :=
  match header.validRound with
  | none => lr = none ∨ lv = some header.value
  | some vr => (∀ r, lr = some r → r ≤ vr) ∨ lv = some header.value

def KernelAllows (Q : Quorum Signer) (H : History Signer Value)
    (lr : Option Nat) (lv : Option Value) (header : Header Value) : Prop :=
  lr = none ∨ lv = some header.value ∨
    ∃ vr, vr < header.round ∧ (∀ r, lr = some r → r ≤ vr) ∧
      Certificate Q H header.height vr .prevote (some header.value)

/-- The source PV branch implies the kernel evidence guard only with the
    admitted strict-older-round and historical-justification invariant. -/
theorem pv_branch_with_provenance
    {Q : Quorum Signer} {H : History Signer Value}
    {lr : Option Nat} {lv : Option Value} {header : Header Value}
    (branch : BranchAllows lr lv header)
    (provenance : header.validRound ≠ none → Justified Q H header) :
    KernelAllows Q H lr lv header := by
  cases hv : header.validRound with
  | none =>
      have b : lr = none ∨ lv = some header.value := by
        simpa [BranchAllows, hv] using branch
      rcases b with unlocked | same
      · exact Or.inl unlocked
      · exact Or.inr (Or.inl same)
  | some vr =>
      have b : (∀ r, lr = some r → r ≤ vr) ∨ lv = some header.value := by
        simpa [BranchAllows, hv] using branch
      rcases b with dominates | same
      · obtain ⟨oldRound, oldHeader, older, cert⟩ := provenance (by simp [hv])
        have roundsEqual : vr = oldRound := Option.some.inj (hv.symm.trans oldHeader)
        subst oldRound
        exact Or.inr (Or.inr ⟨vr, older, dominates, cert⟩)
      · exact Or.inr (Or.inl same)

#print axioms empty_wellFormed
#print axioms put_wellFormed
#print axioms prune_wellFormed
#print axioms row_history_mono
#print axioms row_quorum_is_historical
#print axioms packet_quorum_is_historical
#print axioms certificate_history_mono
#print axioms justified_history_mono
#print axioms exact_latch_or_fresh_formA
#print axioms pv_branch_with_provenance
end TenderlinkEvidenceAudit
