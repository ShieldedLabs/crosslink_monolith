module

public import MergeAuth

/-!
# Sparse authentication in a v3 parent

Each tree is a map indexed by actual positions. The prover may supply a
sibling only where the sampled frontier has no digest for that position.
The order of internal allocations in Rust is a separate refinement question.
-/

@[expose] public section
namespace RecursiveV3.Sparse
open FatPointer.Blake3 FatPointer.MergeAuth

/-- Little-endian words of the public, zero-padded WHIR domain strings. -/
def leafKey : Digest := #v[0x736f7243, 0x6e696c73, 0x33762f6b, 0x4948572f,
  0x656c2f52, 0x00006661, 0, 0]

def nodeKey : Digest := #v[0x736f7243, 0x6e696c73, 0x33762f6b, 0x4948572f,
  0x6f6e2f52, 0x00006564, 0, 0]

theorem keys_differ : leafKey ≠ nodeKey := by decide

abbrev Values := Nat → Digest
/-- Indexed by remaining depth minus one, then by the missing node's position. -/
abbrev Advice := Nat → Values

def parents (qs : List Nat) : List Nat := (qs.map (· / 2)).eraseDups

theorem parent_mem {qs : List Nat} {j : Nat} :
    j ∈ parents qs ↔ ∃ i ∈ qs, i / 2 = j := by simp [parents]

def Inside (d : Nat) (qs : List Nat) : Prop :=
  qs ≠ [] ∧ ∀ i ∈ qs, i < 2 ^ d

private theorem has_position {qs : List Nat} : (∃ i, i ∈ qs) ↔ qs ≠ [] := by
  cases qs <;> simp

theorem inside_step (d : Nat) (qs : List Nat) :
    Inside d (parents qs) ↔ Inside (d + 1) qs := by
  have nz : parents qs ≠ [] ↔ qs ≠ [] := by
    rw [← has_position, ← has_position]
    constructor
    · rintro ⟨i, hi⟩
      obtain ⟨j, hj, _⟩ := parent_mem.mp hi
      exact ⟨j, hj⟩
    · rintro ⟨i, hi⟩
      exact ⟨_, parent_mem.mpr ⟨i, hi, rfl⟩⟩
  rw [Inside, Inside, nz, pow_succ]
  apply and_congr_right
  intro _
  constructor
  · intro h i hi
    exact (Nat.div_lt_iff_lt_mul (by decide : 0 < 2)).mp (h _ (parent_mem.mpr ⟨i, hi, rfl⟩))
  · intro h j hj
    obtain ⟨i, hi, rfl⟩ := parent_mem.mp hj
    exact (Nat.div_lt_iff_lt_mul (by decide : 0 < 2)).mpr (h _ hi)

/-- At a covered position the prover-supplied sibling is ignored. -/
def source (qs : List Nat) (values omitted : Values) (i : Nat) : Digest :=
  if i ∈ qs then values i else omitted i

def ascend (qs : List Nat) (values omitted : Values) : Values :=
  fun j => parent nodeKey (source qs values omitted (2*j))
    (source qs values omitted (2*j+1))

/-- Direct replay of a shared opening, with a single root comparison. -/
def computed (missing : Advice) : Nat → List Nat → Values → Digest
  | 0, _, values => values 0
  | d+1, qs, values => computed missing d (parents qs) (ascend qs values (missing d))

/-- Internal wires are existential. At every active parent an entire
keyed compression must satisfy the carry and output gates. Unused cells
have no constraints and must never affect the root. -/
def Wired (missing : Advice) (root : Digest) : Nat → List Nat → Values → Prop
  | 0, qs, values => qs ≠ [] ∧ (∀ i ∈ qs, i = 0) ∧ values 0 = root
  | d+1, qs, values =>
    ∃ next : Values,
      (∀ j ∈ parents qs, Linked nodeKey true
        [source qs values (missing d) (2*j) ++ source qs values (missing d) (2*j+1)]
        (next j)) ∧ Wired missing root d (parents qs) next

theorem source_congr {qs : List Nat} {v w : Values}
    (same : ∀ i ∈ qs, v i = w i) (absent : Values) (i : Nat) :
    source qs v absent i = source qs w absent i := by
  unfold source
  split
  · exact same _ ‹_›
  · rfl

theorem computed_congr {d : Nat} {qs : List Nat} {v w : Values} (missing : Advice)
    (inside : Inside d qs) (same : ∀ i ∈ qs, v i = w i) :
    computed missing d qs v = computed missing d qs w := by
  cases d with
  | zero =>
    obtain ⟨i, hi⟩ := has_position.mpr inside.1
    have hz : i = 0 := by simpa using inside.2 i hi
    subst i
    exact same 0 hi
  | succ d =>
    have h : ascend qs v (missing d) = ascend qs w (missing d) := by
      funext j
      simp only [ascend, source_congr same]
    rw [computed, computed, h]

theorem wired_iff (missing : Advice) (root : Digest) (d : Nat) (qs : List Nat) (v : Values) :
    Wired missing root d qs v ↔ Inside d qs ∧ computed missing d qs v = root := by
  induction d generalizing qs v with
  | zero => simp [Wired, Inside, computed, and_assoc]
  | succ d ih =>
    rw [Wired, computed]
    constructor
    · rintro ⟨next, wire, rest⟩
      obtain ⟨inside, ok⟩ := (ih _ _).mp rest
      have same : ∀ j ∈ parents qs, ascend qs v (missing d) j = next j :=
        fun j hj => (linked_iff ..).mp (wire j hj)
      exact ⟨(inside_step ..).mp inside, (computed_congr missing inside same).trans ok⟩
    · rintro ⟨inside, ok⟩
      exact ⟨ascend qs v (missing d), fun j _ => (linked_iff ..).mpr rfl,
        (ih ..).mpr ⟨(inside_step ..).mpr inside, ok⟩⟩

def peer (i : Nat) : Nat := if i % 2 = 0 then i+1 else i-1

/-- Expand one shared opening in the original query's path order. -/
def siblings (missing : Advice) : Nat → List Nat → Values → Nat → List Digest
  | 0, _, _, _ => []
  | d+1, qs, v, i =>
    source qs v (missing d) (peer i) ::
      siblings missing d (parents qs) (ascend qs v (missing d)) (i/2)

theorem siblings_length (missing : Advice) (d : Nat) (qs : List Nat) (v : Values) (i : Nat) :
    (siblings missing d qs v i).length = d := by
  induction d generalizing qs v i <;> simp_all [siblings]

theorem orientation (qs : List Nat) (v w : Values) (i : Nat) (hi : i ∈ qs) :
    (if i % 2 = 0 then parent nodeKey (v i) (source qs v w (peer i))
     else parent nodeKey (source qs v w (peer i)) (v i)) = ascend qs v w (i/2) := by
  unfold ascend
  have used : source qs v w i = v i := ite_eq_left hi
  by_cases even : i % 2 = 0
  · rw [ite_eq_left even, show 2*(i/2) = i by omega, used, peer, ite_eq_left even]
  · rw [ite_eq_right even, show 2*(i/2)+1 = i by omega, used, peer, ite_eq_right even,
      show 2*(i/2) = i-1 by omega]

theorem climb_computed (missing : Advice) {d : Nat} {qs : List Nat} {v : Values}
    (h : Inside d qs) (i : Nat) (hi : i ∈ qs) :
    climb nodeKey i (v i) (siblings missing d qs v i) = computed missing d qs v := by
  induction d generalizing qs v i with
  | zero =>
    have hz : i = 0 := by simpa using h.2 i hi
    subst i
    rfl
  | succ d ih =>
    simp only [siblings, climb, orientation qs v (missing d) i hi, computed]
    exact ih ((inside_step ..).mpr h) (i/2) (parent_mem.mpr ⟨i, hi, rfl⟩)

/-- Every occurrence in the original request gets a path of the right
depth, including occurrences omitted by the sorting and sharing step. -/
theorem each_path {missing : Advice} {root : Digest} {d : Nat} {qs : List Nat} {v : Values}
    (h : Wired missing root d qs v) {i : Nat} (hi : i ∈ qs) :
    i < 2^d ∧ (siblings missing d qs v i).length = d ∧
      Path nodeKey i (v i) (siblings missing d qs v i) root := by
  obtain ⟨inside, ok⟩ := (wired_iff ..).mp h
  exact ⟨inside.2 i hi, siblings_length .., (path_iff ..).mpr
    ((climb_computed missing inside i hi).trans ok)⟩

end RecursiveV3.Sparse
