module

public import Recursion
public import FlatRoster
public import LinkSumcheck

@[expose] public section

/-!
The assumptions below are interfaces to the unverified components. In
particular, a successful execution must really provide the records and
opening witnesses to which the VM proof binds. No knowledge extractor
for the actual VM proof is constructed here.
-/
namespace FatPointer.Security
open FatPointer.Recursive

variable {n : Nat} {S R B X F W P D : Type} [Add F] [Mul F]
variable (m : Model n S R B X F W P D)

/-- A decoded native record. The vote identity, expected ordered roster
commitment and bitmap are part of S. 'auth' means the decoded record
corresponds to all those expected values. 'signedBy' is indexed by the
statement and its public key, not just by the key. -/
structure Rules (S R : Type) where
  roster : S → R → FlatRoster.Input
  auth : S → FlatRoster.Input → Prop
  signedBy : S → Nat → Prop

variable (v : Rules S R)

def GoodVote (s : S) (r : R) : Prop :=
  let a := v.roster s r
  v.auth s a ∧ FlatRoster.Valid a ∧
  ∀ i ∈ FlatRoster.signers a, v.signedBy s (a.key i)

/-- Extracted guest data for this particular proof and input. 'agrees'
below only concerns this pair of evaluated hash inputs. -/
structure Execution (m : Model n S R B X F W P D) (d : D) where
  records : Records n B X F
  openings : Fin n → W
  hashed : digest m records = d
  checked : ∀ i, Guest m (records i) (openings i)

/-- Under component obligations, acceptance establishes quorum, key
uniqueness and a signature for each selected key for *each* input
statement. No stake is ever pooled across children. -/
theorem conditional_soundness
    {s : Fin n → S} {rs : Fin n → R} {xs : Fin n → X} {p : P}
    (accepted : Accepts m s rs xs p)
    (execution : ∀ d, m.checkVM d p → Execution m d)
    (agrees : ∀ (a : Records n B X F) (checked : m.checkVM (digest m a) p),
      (∀ i, Rebuild m (s i) (rs i) (a i) ∧ (a i).point = xs i) →
      ¬ Mismatch m a (execution _ checked).records)
    (parse : ∀ i b f, m.reduce (s i) (rs i) = some (b,f) →
      v.auth (s i) (v.roster (s i) (rs i)) ∧ FlatRoster.check (v.roster (s i) (rs i)) = true)
    (signature : ∀ i w, Standalone m (s i) (rs i) w →
      ∀ j, FlatRoster.selected (v.roster (s i) (rs i)) j = true →
        v.signedBy (s i) ((v.roster (s i) (rs i)).key j)) :
    ∀ i, GoodVote v (s i) (rs i) := by
  obtain ⟨_,_,a,host,checked⟩ := accepted
  let e := execution _ checked
  have same : a = e.records :=
    (bind m e.hashed.symm).resolve_right (agrees a checked host)
  intro i
  obtain ⟨f,hr,_⟩ := (host i).1
  obtain ⟨auth,ok⟩ := parse i _ f hr
  have hg : Guest m (a i) (e.openings i) := by rw [congrFun same i]; exact e.checked i
  have standalone := (join_iff m (s i) (rs i) (e.openings i)).mpr
    ⟨a i,(host i).1,hg⟩
  refine ⟨auth,(FlatRoster.check_iff _).mp ok,?_⟩
  intro j hj
  exact signature i _ standalone j (Finset.mem_filter.mp hj).2

/-- The reverse direction uses a witness builder for the standalone
proof and a complete VM prover. No hash binding assumption is required. -/
theorem conditional_completeness
    {s : Fin n → S} {rs : Fin n → R}
    (lo : 2 ≤ n) (hi : n ≤ 8)
    (votes : ∀ i, GoodVote v (s i) (rs i))
    (builder : ∀ i, let a := v.roster (s i) (rs i)
      v.auth (s i) a → FlatRoster.check a = true →
      (∀ j ∈ FlatRoster.signers a, v.signedBy (s i) (a.key j)) →
      ∃ w, Standalone m (s i) (rs i) w)
    (vm : ∀ d, Executable m d → ∃ p, m.checkVM d p) :
    ∃ xs p, Accepts m s rs xs p := by
  classical
  have witnesses : ∀ i, ∃ w, Standalone m (s i) (rs i) w :=
    fun i => builder i (votes i).1 ((FlatRoster.check_iff _).mpr (votes i).2.1) (votes i).2.2
  exact complete m (ws := fun i => Classical.choose (witnesses i)) lo hi
    (fun i => Classical.choose_spec (witnesses i)) vm

/-- Two votes that an honest key cannot sign together cannot both pass
on the same roster if faulty stake is at most a third. The non-equivocation
rule must be supplied by consensus for this particular pair of votes. -/
theorem no_conflict {s t : S} {r u : R}
    (same : FlatRoster.SameRoster (v.roster s r) (v.roster t u))
    (faulty : Finset ℕ)
    (bound : 3 * (∑ i ∈ faulty, ((v.roster s r).stake i).val) ≤ FlatRoster.total (v.roster s r))
    (honest : ∀ i < (v.roster s r).seats, i ∉ faulty →
      v.signedBy s ((v.roster s r).key i) → ¬ v.signedBy t ((v.roster s r).key i)) :
    ¬ (GoodVote v s r ∧ GoodVote v t u) := by
  rintro ⟨a,b⟩
  obtain ⟨i,ia,ib,good,key⟩ := FlatRoster.honest_overlap
    ((FlatRoster.check_iff _).mpr a.2.1) ((FlatRoster.check_iff _).mpr b.2.1) same faulty bound
  apply honest i (Finset.mem_range.mp (Finset.mem_filter.mp ia).1) good (a.2.2 i ia)
  rw [key]
  exact b.2.2 i ib

end FatPointer.Security

namespace FatPointer.LinkSumcheck
/-- At most 20 binary folds are needed for 1,024 × 561 calls. -/
theorem rows_fit {v : Nat} (hv : v ≤ 1024) : v * 561 ≤ 2^20 := by omega

/-- A bound on the number of accepting paths, scaled to avoid division.
For a field of cardinality 2^192 this is a fraction at most 40 / 2^192.
Only the interactive link sumcheck is covered. -/
theorem at_most_twenty {F : Type} [Field F] [Fintype F] [DecidableEq F]
    (two : (1 : F) + 1 = 0) (card : Fintype.card F = 2^192)
    (h p : List F → F × F) (k : Nat) (hk : k ≤ 20)
    (s u : F) (wrong : s ≠ u) :
    paths h p k [] s u * 2^192 ≤ 40 * Fintype.card F ^ k := by
  have b := soundness two h p k [] s u wrong
  rw [← card]
  exact b.trans (Nat.mul_le_mul_right _ (by omega))
end FatPointer.LinkSumcheck
