module

public import FlatAuthority

/-!
# External signing records and the stake outside a compromise set

An example of the external data a caller would have to justify. No
certificate can certify this history by itself. Each use of any replica
of one signing key counts, even repeated signatures for one vote or
uses for other purposes. An endorsement records the exact 76 vote bytes.
The per-key limit is from BLINCS wire revision 2026-12-10-r2.

The final bound requires the uninstantiated authorisation goal, a trusted
record of uses, and a separate limit on the stake of compromised keys.
No protocol, history oracle or numerical security bound is provided here.
-/

@[expose] public section
namespace FlatContract
open FlatSpec
open scoped ENNReal

/-- One signature under the enrolled public key. A non-vote use is counted
    but never authorises a precommit. No secret material is recorded. -/
structure SigningUse where
  key : Octets 48
  vote : Option (Octets 76)
deriving DecidableEq

namespace SigningUse

def limit : Nat := 1_000_000_000

def endorsements (key : Octets 48) (v : Vote) : SigningUse :=
  ⟨key, some (voteWire v)⟩

theorem exact_vote {k k' : Octets 48} {v v' : Vote} :
    endorsements k v = endorsements k' v' ↔ k = k' ∧ v = v' := by
  simp [endorsements, voteWire.injective.eq_iff]

def count (uses : List SigningUse) (key : Octets 48) : Nat :=
  (uses.map SigningUse.key).count key

/-- The budget must aggregate all copies, including two signing replicas
    with disjoint logs. It never resets at a roster or epoch boundary. -/
theorem aggregate (xs ys : List SigningUse) (k : Octets 48) :
    count (xs ++ ys) k = count xs k + count ys k := by
  simp [count, List.count_append]

theorem another (xs : List SigningUse) (event : SigningUse) :
    count (xs ++ [event]) event.key ≤ limit ↔ count xs event.key < limit := by
  rw [aggregate]
  have single : count [event] event.key = 1 := by simp [count]
  rw [single]
  omega

theorem repeated (xs : List SigningUse) (event : SigningUse) :
    count (xs ++ [event, event]) event.key = count xs event.key + 2 := by
  rw [aggregate]
  simp [count]

end SigningUse

/-- The caller fixes the actual authoritative roster. This record is
    external evidence for the security experiment, not a verifier input.
    There is no inference from a mathematically valid signature to a log. -/
structure SigningRecord where
  expected : Statement
  members : Roster expected
  root : rosterDigest members = expected.rosterRoot
  uses : List SigningUse
  compromised : Finset (Octets 48)

namespace SigningRecord
variable (r : SigningRecord)

def exposed : Finset (Fin r.expected.seats.val) :=
  Finset.univ.filter fun i => (r.members i).key ∈ r.compromised

def accountable : Finset (Fin r.expected.seats.val) :=
  r.expected.signers \ r.exposed

def authority : Authority where
  expected := r.expected
  members := r.members
  root := r.root
  allowed := Finset.univ.filter fun i =>
    (r.members i).key ∈ r.compromised ∨
    SigningUse.endorsements (r.members i).key r.expected.vote ∈ r.uses

/-- A per-key assumption on all recorded uses for each uncompromised member.
    Including all replicas, authenticating the record and associating keys
    with enrolled signing material are responsibilities of the caller. -/
def WithinBudget : Prop :=
  ∀ i, (r.members i).key ∉ r.compromised →
    SigningUse.count r.uses (r.members i).key ≤ SigningUse.limit

def BoundedCompromise : Prop :=
  3 * Overlap.stake r.members r.exposed ≤ totalStake r.members

/-- More than a third of stake comes from distinct marked positions
    outside the compromised set, with actual endorsements of the vote. -/
def Endorsed : Prop :=
  Admissible r.expected r.members ∧
  totalStake r.members < 3 * Overlap.stake r.members r.accountable ∧
  ∀ i ∈ r.accountable,
    (r.members i).key ∉ r.compromised ∧
    SigningUse.endorsements (r.members i).key r.expected.vote ∈ r.uses ∧
    SigningUse.count r.uses (r.members i).key ≤ SigningUse.limit

theorem endorsed (budget : r.WithinBudget) (cap : r.BoundedCompromise)
    (auth : r.authority.Authorised) : r.Endorsed := by
  have ok : Admissible r.expected r.members := auth.1
  refine ⟨ok, ?_, ?_⟩
  · have part := Finset.sum_inter_add_sum_sdiff r.expected.signers r.exposed
      (fun i => (r.members i).stake.val)
    have smaller : Overlap.stake r.members (r.expected.signers ∩ r.exposed) ≤
        Overlap.stake r.members r.exposed :=
      Finset.sum_le_sum_of_subset (Finset.inter_subset_right)
    have q := ok.quorum
    unfold BoundedCompromise at cap
    unfold signedStake at q
    unfold accountable Overlap.stake at *
    omega
  · intro i hi
    obtain ⟨selected, safe⟩ := Finset.mem_sdiff.mp hi
    have clean : (r.members i).key ∉ r.compromised := by
      simpa [exposed] using safe
    have allowed := auth.2 selected
    change i ∈ Finset.univ.filter _ at allowed
    exact ⟨clean, (Finset.mem_filter.mp allowed).2.resolve_left clean, budget i clean⟩

end SigningRecord

/-- If the same strict extractor satisfies all the required bounds then
    the issuer record also supports a stake statement. This implication
    takes the external history and the compromise bound as premises. -/
theorem AuthorisationGoal.endorsements {m : Model} {S : System} {c : Config}
    {claim : Claim m S c} {record : claim.experiment.Auxiliary → SigningRecord}
    {roster sig : ℝ≥0∞}
    (h : AuthorisationGoal claim (fun z => (record z).authority) roster sig)
    (a : claim.experiment.Program) (z : claim.experiment.Auxiliary)
    (scope : InScope claim.experiment claim.budget a z)
    (budget : (record z).WithinBudget) (cap : (record z).BoundedCompromise) :
    (claim.experiment.run a z).toOuterMeasure
      {x | (record z).authority.Delivered S c x ∧ ¬ (record z).Endorsed} ≤
      claim.extraction + (roster + sig) + claim.distribution := by
  apply le_trans _ (h.delivery a z scope)
  apply (claim.experiment.run a z).toOuterMeasure.mono
  intro x bad
  exact ⟨bad.1, fun auth => bad.2 ((record z).endorsed budget cap auth)⟩

end FlatContract
