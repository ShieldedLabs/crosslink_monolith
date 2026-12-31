module
public import NamedAdmission
public import NamedRosterHash
public import RosterTree

@[expose] public section
namespace NamedRoster.Tree
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open Compact.Portable.Standard

def padding : Bytes := List.replicate 32 0

def row (bytes : Bytes) (seat : Nat) : Bytes := (bytes.drop (88 * seat)).take 88

def leaf (row : Bytes) : Bytes := (Blake3Chunk.derive Hash.leafDomain row).getD padding

def branch (left right : Bytes) : Bytes :=
  (Blake3Chunk.derive Hash.nodeDomain (left ++ right)).getD padding

/-- An ordered, padded binary Merkle tree. A missing leaf contributes
    the zero digest. Parents of missing leaves are still hashed. -/
def subtree (rows : Bytes) : Nat → Nat → Bytes
  | 0, seat => if 88 * seat < rows.length then leaf (row rows seat) else padding
  | depth + 1, seat => branch (subtree rows depth seat) (subtree rows depth (seat + 2 ^ depth))

def validRows (rows : Bytes) (n : Nat) : Bool :=
  (List.range n).all fun i =>
    decide (Pilot.stake rows i ≠ 0) &&
      (List.range i).all fun j => finalizer rows i != finalizer rows j

def digest (rows : Bytes) : Bytes :=
  let n := rows.length / 88
  if 0 < n ∧ n ≤ 1024 ∧ 88 * n = rows.length ∧ validRows rows n = true then
    subtree rows (Nat.clog 2 n) 0
  else padding

theorem validRows_iff (rows : Bytes) (n : Nat) (fits : 88 * n ≤ rows.length) :
    validRows rows n = true ↔
      (∀ i < n, Pilot.stake rows i ≠ 0) ∧
      (∀ i < n, ∀ j < i, ¬ Pilot.sameFinalizer rows i j) := by
  simp only [validRows, List.all_eq_true, List.mem_range, Bool.and_eq_true, decide_eq_true_eq,
    bne_iff_ne]
  constructor
  · intro all
    exact ⟨fun i hi => (all i hi).1, fun i hi j hj same =>
      (all i hi).2 j hj ((same_finalizer_iff rows i j (by omega) (by omega)).mp same)⟩
  · intro ⟨weights, unique⟩ i hi
    exact ⟨weights i hi, fun j hj eq =>
      unique i hi j hj ((same_finalizer_iff rows i j (by omega) (by omega)).mpr eq)⟩

private theorem padding_bytes : rootBytes (Array.repeat 32#usize 0#u8) = padding := by
  simp [rootBytes, Array.repeat, padding]

theorem subtree_checked (rows : Slice U8) (n depth : Nat) (start width : Usize)
    (aligned : rows.val.length = 88 * n) (pow : width.val = 2 ^ depth)
    (fits : start.val + width.val ≤ 1024) :
    RustRoster.subtree standard rows start width ⦃ out =>
      rootBytes out = subtree (bytes rows) depth start.val ⦄ := by
  induction depth generalizing start width with
  | zero =>
    have one : width = 1#usize := UScalar.eq_of_val_eq pow
    rw [RustRoster.subtree, ite_eq_left one]
    step as ⟨pos, atRow⟩
    rw [subtree, bytes_length]
    split
    · rw [ite_eq_right (by scalar_tac)]
      simpa [spec_ok] using padding_bytes
    · rw [ite_eq_left (by scalar_tac)]
      step as ⟨front, rest, _, remaining, _, suffix⟩
      step as ⟨block, tail, count, _, headSlice, _⟩
      have length88 : block.val.length = 88 := by scalar_tac
      apply spec_mono (Hash.leaf block length88)
      intro result eq
      have readRow : bytes block = row (bytes rows) start.val := by
        simp [bytes, row, headSlice, suffix, atRow]
      rw [readRow] at eq
      simp [leaf, ← eq]
  | succ depth ih =>
    rw [pow_succ] at pow
    have positive := Nat.two_pow_pos depth
    have other : width ≠ 1#usize := by scalar_tac
    rw [RustRoster.subtree, ite_eq_right other]
    step as ⟨half, hhalf⟩
    have size : half.val = 2 ^ depth := by omega
    apply spec_bind (ih start half size (by omega))
    intro left hl
    step as ⟨next, offset⟩
    apply spec_bind (ih next half size (by omega))
    intro right hr
    apply spec_mono (Hash.node left right)
    intro result eq
    rw [offset, size] at hr
    simp [subtree, branch, ← hl, ← hr, ← eq]

/-- The standard Rust root agrees for every representable slice, including
    zero, misaligned, oversized and malformed rosters. -/
theorem standard_root (rows : Slice U8) :
    RustRoster.standard_root rows ⦃ out => rootBytes out = digest (bytes rows) ⦄ := by
  unfold RustRoster.standard_root RustRoster.roster_root digest
  simp only [bytes_length]
  step as ⟨n, hn⟩
  have count : n.val = rows.val.length / 88 := by scalar_tac
  rw [← count]
  split
  · rw [ite_eq_right (by scalar_tac)]
    simpa [spec_ok] using padding_bytes
  split
  · rw [ite_eq_right (by scalar_tac)]
    simpa [spec_ok] using padding_bytes
  step as ⟨len, hlen⟩
  split
  · rw [ite_eq_right (by scalar_tac)]
    simpa [spec_ok] using padding_bytes
  have fits : 88 * n.val = rows.val.length := by scalar_tac
  have cap : n.val ≤ 1024 := by scalar_tac
  have positive : 0 < n.val := by scalar_tac
  apply spec_bind (valid_rows_spec rows n cap fits.le)
  intro good agrees
  have rowsOK : good = true ↔ validRows (bytes rows) n.val = true :=
    agrees.trans (validRows_iff _ _ (by rw [bytes_length]; omega)).symm
  split
  · rename_i yes
    rw [ite_eq_left ⟨positive, cap, fits, rowsOK.mp yes⟩]
    apply spec_bind (Compact.Portable.Tree.width n cap)
    intro wide dimensions
    have bound : 2 ^ Nat.clog 2 n.val ≤ 2 ^ 10 :=
      Nat.pow_le_pow_right (by decide) (Nat.clog_le_of_le_pow cap)
    exact subtree_checked rows n.val _ 0#usize wide fits.symm dimensions (by scalar_tac)
  · rename_i no
    rw [ite_eq_right (fun h => no (rowsOK.mpr h.2.2.2))]
    simpa [spec_ok] using padding_bytes

end NamedRoster.Tree
