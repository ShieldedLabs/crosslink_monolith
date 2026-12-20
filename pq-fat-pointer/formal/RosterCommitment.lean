module

public import FlatApplication

/-!
# What equality of ordered roster commitments requires

Inputs to BLAKE3 are separated into leaf and internal-node domains.
The only hash hypothesis below concerns inputs in the two actual trees
being compared. Both trees must have the *same external roster length*.
No global injectivity property of a fixed-length digest is assumed.
-/

@[expose] public section
namespace FlatSpec

theorem Member.leafInput_length (m : Member) : m.leafInput.length = 56 := by
  simp [leafInput, m.key.property]

/-- Before hashing, the public key and stake have a unique interpretation.
    The eight-byte field encodes the widened value without truncation. -/
theorem Member.leafInput_injective : Function.Injective Member.leafInput := by
  rintro ⟨ka, sa⟩ ⟨kb, sb⟩ eq
  obtain ⟨k, s⟩ := List.append_inj eq (ka.property.trans kb.property.symm)
  have sameKey : ka = kb := Subtype.ext k
  have read := congrArg RosterSpec.le s
  change RosterSpec.le (littleEndian 8 sa.val) = RosterSpec.le (littleEndian 8 sb.val) at read
  rw [littleEndian_read (by have := sa.isLt; omega),
      littleEndian_read (by have := sb.isLt; omega)] at read
  exact congrArg₂ Member.mk sameKey (Fin.ext read)

theorem branchInput_injective {l r l' r' : Digest}
    (e : l.val ++ r.val = l'.val ++ r'.val) : l = l' ∧ r = r' := by
  obtain ⟨a, b⟩ := List.append_inj e (l.property.trans l'.property.symm)
  exact ⟨Subtype.ext a, Subtype.ext b⟩

namespace Commitment
variable {n : Nat}

/-- The exact calls made by one tree. Padding leaves make no derive-key call. -/
def leaves (r : Fin n → Member) : List Bytes :=
  List.ofFn fun i => (r i).leafInput

def parentInput (r : Fin n → Member) (depth start : Nat) : Bytes :=
  (subtree r depth start).val ++ (subtree r depth (start + 2^depth)).val

def parents (r : Fin n → Member) : Nat → Nat → List Bytes
  | 0, _ => []
  | d+1, k => parentInput r d k :: (parents r d k ++ parents r d (k + 2^d))

theorem leaves_length (r : Fin n → Member) : (leaves r).length = n :=
  List.length_ofFn

theorem parentInput_length (r : Fin n → Member) (d k : Nat) :
    (parentInput r d k).length = 64 := by
  unfold parentInput
  rw [List.length_append, (subtree _ _ _).property, (subtree _ _ _).property]

theorem parents_length (r : Fin n → Member) (depth start : Nat) :
    (parents r depth start).length = 2^depth - 1 := by
  induction depth generalizing start with
  | zero => simp [parents]
  | succ d ih =>
    rw [parents, List.length_cons, List.length_append, ih, ih, pow_succ]
    have := Nat.two_pow_pos d
    omega

/-- The hypothesis ranges over at most 1,024 leaf calls and 1,023 branch
    calls per admissible tree, including all internal padding subtrees. -/
theorem call_bounds (r : Fin n → Member) (cap : n ≤ 1024) :
    (leaves r).length ≤ 1024 ∧ (parents r (Nat.clog 2 n) 0).length ≤ 1023 := by
  rw [leaves_length, parents_length]
  have d : Nat.clog 2 n ≤ 10 := Nat.clog_le_of_le_pow cap
  have : 2 ^ Nat.clog 2 n ≤ 2^10 := Nat.pow_le_pow_right (by decide) d
  omega

/-- A local premise about the two finite lists. Repeated inputs are allowed.
    The premise is explicit even when one of the lists is empty. -/
def Separates (domain : Bytes) (xs ys : List Bytes) : Prop :=
  ∀ x ∈ xs, ∀ y ∈ ys, ApplicationHash.derive domain x = ApplicationHash.derive domain y → x = y

structure BindingOn (a b : Fin n → Member) : Prop where
  leaf : Separates leafDomain (leaves a) (leaves b)
  node : Separates branchDomain (parents a (Nat.clog 2 n) 0) (parents b (Nat.clog 2 n) 0)

private theorem children {a b : Fin n → Member} {d k : Nat}
    (bound : Separates branchDomain (parents a (d+1) k) (parents b (d+1) k))
    (same : subtree a (d+1) k = subtree b (d+1) k) :
    subtree a d k = subtree b d k ∧
    subtree a d (k + 2^d) = subtree b d (k + 2^d) := by
  have pair := bound (parentInput a d k) (by simp [parents])
    (parentInput b d k) (by simp [parents]) (congrArg Subtype.val same)
  exact branchInput_injective pair

private theorem descend {a b : Fin n → Member} (depth start : Nat)
    (leaf : Separates leafDomain (leaves a) (leaves b))
    (node : Separates branchDomain (parents a depth start) (parents b depth start))
    (same : subtree a depth start = subtree b depth start)
    (i : Fin n) (lo : start ≤ i.val) (hi : i.val < start + 2^depth) : a i = b i := by
  induction depth generalizing start with
  | zero =>
    have pos : start = i.val := by omega
    subst start
    rw [subtree, subtree, dite_eq_left i.isLt, dite_eq_left i.isLt] at same
    exact Member.leafInput_injective (leaf _ (List.mem_ofFn.mpr ⟨i, rfl⟩)
      _ (List.mem_ofFn.mpr ⟨i, rfl⟩) (congrArg Subtype.val same))
  | succ d ih =>
    obtain ⟨l, r⟩ := children node same
    rw [parents, parents] at node
    rw [pow_succ] at hi
    by_cases left : i.val < start + 2^d
    · refine ih start ?_ l lo left
      intro x hx y hy
      exact node x (List.mem_cons_of_mem _ (List.mem_append_left _ hx))
        y (List.mem_cons_of_mem _ (List.mem_append_left _ hy))
    · refine ih (start + 2^d) ?_ r (by omega) (by omega)
      intro x hx y hy
      exact node x (List.mem_cons_of_mem _ (List.mem_append_right _ hx))
        y (List.mem_cons_of_mem _ (List.mem_append_right _ hy))

/-- Equality in the specified fixed-length context preserves every row,
    its stake and its position under the two stated hash premises. -/
theorem BindingOn.ordered {a b : Fin n → Member} (h : BindingOn a b)
    (eq : rosterDigest a = rosterDigest b) : a = b := by
  funext i
  exact descend _ _ h.leaf h.node eq i (Nat.zero_le _)
    (by simpa using i.isLt.trans_le (Nat.le_pow_clog (by decide : 1 < 2) n))

/-- Reindex along equality of the public lengths only. -/
def align {m : Nat} (eq : n = m) (r : Fin m → Member) : Fin n → Member :=
  fun i => r (i.cast eq)

theorem digest_align {m : Nat} (eq : n = m) (r : Fin m → Member) :
    rosterDigest (align eq r) = rosterDigest r := by
  subst m
  rfl

end Commitment

theorem ValidFatPointer.sameRoster {s t : Statement} {a : Witness s} {b : Witness t}
    (ha : ValidFatPointer s a) (hb : ValidFatPointer t b)
    (size : s.seats.val = t.seats.val) (root : s.rosterRoot = t.rosterRoot)
    (binding : Commitment.BindingOn a.roster (Commitment.align size b.roster)) :
    a.roster = Commitment.align size b.roster := by
  apply binding.ordered
  rw [Commitment.digest_align, ha.commitment, hb.commitment, root]

end FlatSpec
