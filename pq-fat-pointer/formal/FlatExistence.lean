module

public import FlatWitness
public import SignatureCorrectness

/-!
# A nonempty language of actual flat votes

All signatures below use the modeled honest signing equations. The proof
of existence is symbolic and independent of the compiler, the test vector
files and assumptions about the strength of BLAKE3. These are mathematical
witnesses, never instructions for generating validator credentials.
-/

@[expose] public section
namespace FlatSpec
open SignatureSpec.Signing

/-- Key material and weights for an honest roster. -/
structure Materials (n : Unsigned 2) where
  seed : Fin n.val → Seed
  random : Fin n.val → Digest
  weight : Fin n.val → Unsigned 4

namespace Materials
variable {n : Unsigned 2} (m : Materials n) (v : Vote) (mask : Octets 128)

def roster (i : Fin n.val) : Member := ⟨keyGen (m.seed i), m.weight i⟩

def statement : Statement := ⟨v, n, mask, rosterDigest m.roster⟩

def witness : Witness (m.statement v mask) where
  roster := m.roster
  signatureAt i :=
    if (m.statement v mask).selected i.val then
      some (signature (m.seed i) (v.message (m.roster i).key) (m.random i))
    else none

/-- For this honest construction all cryptographic equations hold. Invalid
    votes, duplicate keys, bad stake and non-quorum subsets are still refused. -/
theorem valid_iff :
    ValidFatPointer (m.statement v mask) (m.witness v mask) ↔
      Admissible (m.statement v mask) m.roster := by
  refine ⟨fun h => h.admission, fun h => ⟨h, rfl, ?_⟩⟩
  intro i
  unfold SignatureAt
  cases e : (m.statement v mask).selected i.val with
  | false => simp only [witness, e, Bool.false_eq_true, ite_false]
  | true =>
    simp only [witness, e, ite_true, true_and]
    exact signature_correct (m.seed i) (v.message (m.roster i).key) (m.random i)

/-- Distinct public seeds give distinct full keys without a hash assumption. -/
theorem distinct (different : Function.Injective (fun i => publicPart (m.seed i))) :
    Function.Injective fun i => (m.roster i).key := by
  intro i j eq
  apply different
  exact (key_parts (m.seed i)).1.symm.trans
    ((congrArg SignatureSpec.publicSeed eq).trans (key_parts (m.seed j)).1)

end Materials

/-- Select the first n positions and clear every bit above them. -/
def firstBits (n : Nat) : Octets 128 :=
  ⟨List.ofFn fun j : Fin 128 => UInt8.ofNat (2 ^ (n - 8 * j.val) - 1), List.length_ofFn⟩

theorem selected_firstBits {s : Statement} {n : Nat}
    (mask : s.bitmap = firstBits n) (i : Nat) (hi : i < 1024) :
    s.selected i = true ↔ i < n := by
  have bound : i / 8 < (firstBits n).val.length := by rw [(firstBits n).property]; omega
  rw [Statement.selected, mask, List.getD_eq_getElem?_getD, List.getElem?_eq_getElem bound]
  simp only [Option.getD_some, firstBits, List.getElem_ofFn,
    UInt8.toNat_ofNat', Nat.testBit_mod_two_pow, Nat.testBit_two_pow_sub_one,
    Bool.and_eq_true, decide_eq_true_eq]
  omega

/-- Deterministic mathematical examples only. Within a roster, no two
    inputs share a seed half or signing randomizer. This does not model
    production entropy or freshness between signing sessions. -/
def samplePart (n : Unsigned 2) (p : Fin n.val × Fin 3) : Digest :=
  unsigned 32 ⟨3 * p.1.val + p.2.val, by have := n.isLt; omega⟩

theorem samplePart_injective (n : Unsigned 2) : Function.Injective (samplePart n) := by
  rintro ⟨i, a⟩ ⟨j, b⟩ same
  have h : 3 * i.val + a.val = 3 * j.val + b.val :=
    congrArg (@Fin.val (256^32)) ((unsigned 32).injective same)
  have eqIndex : i = j := Fin.ext (by omega)
  have eqPart : a = b := Fin.ext (by omega)
  exact Prod.ext eqIndex eqPart

/-- The three tags distinguish the secret half, public half and randomizer.
    These small predictable values are unsuitable as production keys. -/
def sample (n : Unsigned 2) : Materials n where
  seed i := SignatureSpec.join (samplePart n (i, 0)) (samplePart n (i, 1))
  random i := samplePart n (i, 2)
  weight _ := 1

private theorem sample_distinct (n : Unsigned 2) :
    Function.Injective fun i => ((sample n).roster i).key := by
  apply Materials.distinct
  intro i j eq
  simp only [sample, (seed_parts _ _).2] at eq
  exact congrArg Prod.fst (samplePart_injective n eq)

/-- For every well-formed vote and *every* supported roster size, including
    1,024, there exists a modeled witness selecting all n positions. -/
theorem valid_for_size (v : Vote) (ok : v.wellFormed) (n : Nat)
    (lo : 1 ≤ n) (hi : n ≤ 1024) :
    ∃ (s : Statement) (w : Witness s), s.vote = v ∧ s.seats.val = n ∧
      s.signers.card = n ∧ ValidFatPointer s w := by
  let size : Unsigned 2 := ⟨n, by omega⟩
  let m := sample size
  let s := m.statement v (firstBits n)
  have allBits (i : Fin s.seats.val) : s.selected i.val = true :=
    (selected_firstBits (s := s) (n := n) rfl i.val (lt_of_lt_of_le i.isLt hi)).mpr i.isLt
  have selected : s.signers = Finset.univ := by
    ext i
    simp [Statement.signers, allBits]
  have card : s.signers.card = n := by
    rw [selected, Finset.card_univ, Fintype.card_fin]
    rfl
  refine ⟨s, m.witness v (firstBits n), rfl, rfl, card, (m.valid_iff ..).mpr ?_⟩
  refine ⟨ok, ⟨lo, hi⟩, ?_, fun _ => by change 0 < 1; decide, sample_distinct size, ?_⟩
  · intro i lim
    exact (selected_firstBits (s := s) (n := n) rfl i lim).mp
  · have total : totalStake (s := s) m.roster = n := by
      change (∑ _i : Fin n, (1 : Nat)) = n
      simp
    have same : signedStake (s := s) m.roster = totalStake (s := s) m.roster := by
      unfold signedStake totalStake
      rw [selected]
    change 2 * totalStake (s := s) m.roster < 3 * signedStake (s := s) m.roster
    rw [same, total]
    omega

theorem valid_nonempty :
    ∃ (s : Statement) (w : Witness s), s.seats.val = 1024 ∧
      s.signers.card = 1024 ∧ checkWitness s w = true := by
  let v : Vote := ⟨padding, padding, 1, ⟨2^31, by decide⟩⟩
  obtain ⟨s, w, _, size, selected, ok⟩ :=
    valid_for_size v (by unfold Vote.wellFormed; subst v; decide) 1024 (by decide) le_rfl
  exact ⟨s, w, size, selected, (checkWitness_iff ..).mpr ok⟩

namespace Boundary

/-- Three voters. The first two sign, with weights t and one. The third
    withholds a unit of stake. The root is recomputed after every change. -/
def exampleRoster (t : Unsigned 4) : Materials 3 :=
  { sample 3 with weight := fun i => if i.val = 0 then t else 1 }

def request (v : Vote) (t : Unsigned 4) : Statement :=
  (exampleRoster t).statement v (firstBits 2)

def submitted (v : Vote) (t : Unsigned 4) : Witness (request v t) :=
  (exampleRoster t).witness v (firstBits 2)

theorem stakes (v : Vote) (t : Unsigned 4) :
    signedStake (submitted v t).roster = t.val + 1 ∧
      totalStake (submitted v t).roster = t.val + 2 := by
  have bits (i : Fin 3) : (request v t).selected i.val = true ↔ i.val < 2 :=
    selected_firstBits (n := 2) rfl i.val (by omega)
  constructor
  · unfold signedStake Statement.signers
    rw [Finset.sum_filter]
    change (∑ i : Fin 3, if (request v t).selected i.val then
      (if i.val = 0 then t else (1 : Unsigned 4)).val else 0) = _
    rw [Fin.sum_univ_three]
    simp only [bits]
    rfl
  · change (∑ i : Fin 3, (if i.val = 0 then t else (1 : Unsigned 4)).val) = _
    rw [Fin.sum_univ_three]
    rfl

theorem valid_iff (v : Vote) (ok : v.wellFormed) (t : Unsigned 4) :
    ValidFatPointer (request v t) (submitted v t) ↔ 1 < t.val := by
  obtain ⟨signed, total⟩ := stakes v t
  constructor
  · intro h
    have q := h.admission.quorum
    rw [signed, total] at q
    omega
  · intro high
    refine ((exampleRoster t).valid_iff v (firstBits 2)).mpr
      ⟨ok, by change 1 ≤ 3 ∧ 3 ≤ 1024; decide, ?_, ?_, sample_distinct 3, ?_⟩
    · intro i lim mark
      have selected := (selected_firstBits (s := request v t) (n := 2) rfl i lim).mp mark
      change i < 3
      omega
    · intro i
      change 0 < (if i.val = 0 then t else (1 : Unsigned 4)).val
      split
      · omega
      · decide
    · change 2 * totalStake (submitted v t).roster < 3 * signedStake (submitted v t).roster
      rw [signed, total]
      omega

/-- Both outcomes use modeled signatures on the same well-formed
    vote and the correct commitment for the respective roster. -/
theorem two_thirds (v : Vote) (ok : v.wellFormed) :
    checkWitness (request v 1) (submitted v 1) = false ∧
    checkWitness (request v 2) (submitted v 2) = true := by
  rw [← Bool.not_eq_true, checkWitness_iff, checkWitness_iff, valid_iff v ok, valid_iff v ok]
  decide

end Boundary
end FlatSpec
