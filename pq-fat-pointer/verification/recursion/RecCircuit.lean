module

public import RecSparse

/-!
# The unbatched equations of one WHIR tree

The same BLAKE3 message blocks feed the Merkle paths and the field equations.
The field embedding and extension basis are explicit parameters. Theorems
here precede random linear combination, sumcheck and proof compression.
-/

@[expose] public section
namespace RecursiveV3.Circuit
open FatPointer.Blake3 FatPointer.MergeAuth Sparse

def zeroBlock : Message := Vector.replicate 16 0

/-- Read two successive 32-bit message lanes as one little-endian base word. -/
def words (m : Message) : List Nat := List.ofFn fun i : Fin 8 =>
  (m[2*i.val]'(by omega)).toNat + 2^32 * (m[2*i.val+1]'(by omega)).toNat

@[simp] theorem words_len (m : Message) : (words m).length = 8 := by simp [words]

theorem words_zero : words zeroBlock = List.replicate 8 0 := by decide

theorem whole_zeros (n : Nat) :
    (List.replicate n zeroBlock).flatMap words = List.replicate (8*n) 0 := by
  induction n with
  | zero => rfl
  | succ n ih =>
    rw [List.replicate_succ, List.flatMap_cons, words_zero, ih,
        Nat.mul_succ, Nat.add_comm, List.replicate_add]

theorem words_length (xs : List Message) : (xs.flatMap words).length = 8 * xs.length := by
  induction xs with
  | nil => rfl
  | cons x xs ih =>
    rw [List.flatMap_cons, List.length_append, words_len, ih, List.length_cons,
      Nat.mul_succ, Nat.add_comm]

/-- A leaf retains at least one block. Entire initial zero blocks are public. -/
structure Row where
  first : Message
  rest : List Message

def Row.active (row : Row) : List Message := row.first :: row.rest

inductive Kind | initial | subsequent
  deriving DecidableEq

def Kind.blocks : Kind → Nat
  | .initial => 8
  | .subsequent => 6

structure Query (K : Type) where
  kind : Kind
  used : Nat
  alphas : List K
  positions : List Nat
  depth : Nat
  root : Digest

variable {K : Type}

def Query.padding (q : Query K) := 8 * q.kind.blocks - q.used
def Query.skip (q : Query K) := q.padding / 8
def Query.partial (q : Query K) := q.padding % 8

def Query.Shape (q : Query K) : Prop :=
  0 < q.used ∧ q.used ≤ 8 * q.kind.blocks ∧
  match q.kind with
  | .initial => q.alphas.length = 6
  | .subsequent => q.used = 48 ∧ q.alphas.length = 4

def image (q : Query K) (r : Row) := List.replicate q.skip zeroBlock ++ r.active

def Full (q : Query K) (r : Row) : Prop :=
  (image q r).length = q.kind.blocks ∧
  ((image q r).flatMap words).take q.padding = List.replicate q.padding 0

def Partial (q : Query K) (r : Row) : Prop :=
  q.skip + r.active.length = q.kind.blocks ∧
  (words r.first).take q.partial = List.replicate q.partial 0

theorem all_words (q : Query K) (r : Row) :
    (image q r).flatMap words = List.replicate (8*q.skip) 0 ++ r.active.flatMap words := by
  rw [image, List.flatMap_append, whole_zeros]

/-- Whole omitted blocks plus the constrained start of the first physical
block give exactly the omitted lanes of the original WHIR leaf. -/
theorem padding_iff (q : Query K) (r : Row) : Partial q r ↔ Full q r := by
  have split : q.padding = 8*q.skip + q.partial := by
    unfold Query.skip Query.partial
    omega
  have small : q.partial ≤ (words r.first).length := by
    rw [words_len]; unfold Query.partial; omega
  have h : ((image q r).flatMap words).take q.padding =
      List.replicate (8*q.skip) 0 ++ (words r.first).take q.partial := by
    rw [all_words, split, List.take_append, List.length_replicate,
      List.take_of_length_le (by simp), Nat.add_sub_cancel_left, Row.active, List.flatMap_cons,
      List.take_append_of_le_length small]
  rw [Partial, Full, h, split, List.replicate_add (8*q.skip) q.partial]
  simp only [image, List.length_append, List.length_replicate, List.append_cancel_left_eq]

def hash (q : Query K) (r : Row) : Digest := chain leafKey true (image q r)

/-- The physical trace starts with the public chaining value of the skipped
zero blocks. Only an unskipped first block gets the chunk-start bit. -/
def WiredLeaf (q : Query K) (r : Row) (out : Digest) : Prop :=
  Partial q r ∧ Linked (prefixCV leafKey true (List.replicate q.skip zeroBlock))
    (decide (q.skip = 0)) r.active out

theorem leaf_iff (q : Query K) (r : Row) (out : Digest) :
    WiredLeaf q r out ↔ Full q r ∧ hash q r = out := by
  rw [WiredLeaf, padding_iff, linked_iff, hash, image, Row.active, skip_prefix]
  cases h : q.skip <;> rfl

structure Witness where
  rows : Nat → Row
  missing : Advice

def Direct (q : Query K) (w : Witness) : Prop :=
  q.Shape ∧ (∀ i ∈ q.positions, Full q (w.rows i)) ∧ Inside q.depth q.positions ∧
    computed w.missing q.depth q.positions (fun i => hash q (w.rows i)) = q.root

def Gates (q : Query K) (w : Witness) : Prop :=
  q.Shape ∧ ∃ leaves : Values, (∀ i ∈ q.positions, WiredLeaf q (w.rows i) (leaves i)) ∧
    Wired w.missing q.root q.depth q.positions leaves

theorem gates_iff (q : Query K) (w : Witness) : Gates q w ↔ Direct q w := by
  constructor
  · rintro ⟨shape, leaves, wire, tree⟩
    obtain ⟨inside, ok⟩ := (wired_iff ..).mp tree
    have good := fun i hi => (leaf_iff ..).mp (wire i hi)
    exact ⟨shape, fun i hi => (good i hi).1, inside,
      (computed_congr w.missing inside (fun i hi => (good i hi).2)).trans ok⟩
  · rintro ⟨shape, good, inside, ok⟩
    exact ⟨shape, fun i => hash q (w.rows i), fun i hi => (leaf_iff ..).mpr ⟨good i hi, rfl⟩,
      (wired_iff ..).mpr ⟨inside, ok⟩⟩

theorem opening_at {q : Query K} {w : Witness} (g : Gates q w) (i : Fin q.positions.length) :
    let pos := q.positions.get i
    let leaves := fun j => hash q (w.rows j)
    let path := siblings w.missing q.depth q.positions leaves pos
    Full q (w.rows pos) ∧ pos < 2^q.depth ∧ path.length = q.depth ∧
      Path nodeKey pos (leaves pos) path q.root := by
  obtain ⟨_, good, inside, ok⟩ := (gates_iff ..).mp g
  have hi := List.get_mem q.positions i
  exact ⟨good _ hi, each_path ((wired_iff ..).mpr ⟨inside, ok⟩) hi⟩

section Arithmetic

variable [Field K]

/-- The concrete verifier embeds a base word in limb zero and uses the
two remaining coordinate vectors for the second and third limbs. -/
structure Basis (K : Type) [Field K] where
  embed : Nat → K
  zero : embed 0 = 0
  u : K
  v : K

def triples : List K → List (K × K × K)
  | a :: b :: c :: xs => (a, b, c) :: triples xs
  | _ => []

omit [Field K] in
theorem triples_exact (xs : List K) (h : xs.length % 3 = 0) :
    (triples xs).flatMap limbs = xs := by
  induction xs using triples.induct with
  | case1 a b c xs ih =>
    rw [triples, List.flatMap_cons, ih (by simp only [List.length_cons] at h; omega)]
    rfl
  | case2 xs small =>
    match xs with
    | [] => rfl
    | [_] | [_, _] => simp at h
    | a :: b :: c :: rest => exact False.elim (small a b c rest rfl)

theorem weights_len (alphas : List K) : (weights alphas).length = 2^alphas.length := by
  have aux (x : K) (ws : List K) : (split x ws).length = ws.length * 2 := by
    induction ws <;> simp_all [split, Nat.add_mul]
  induction alphas with
  | nil => rfl
  | cons x xs ih => rw [weights, aux, ih, List.length_cons, pow_succ]

/-- The standalone walk folds reversed base lanes on the first level.
Subsequent levels fold extension elements recovered from triples of words. -/
def directValue (b : Basis K) (q : Query K) (r : Row) : K :=
  let xs := ((image q r).flatMap words).map b.embed
  match q.kind with
  | .initial => foldRow q.alphas xs.reverse
  | .subsequent => foldRow q.alphas ((triples xs).map (unpack b.u b.v))

def coefficients (b : Basis K) (q : Query K) : List K :=
  match q.kind with
  | .initial => (weights q.alphas).reverse
  | .subsequent => (weights q.alphas).flatMap (expand b.u b.v)

/-- The columns of the unskipped blocks are the only data inputs. -/
def projection (b : Basis K) (q : Query K) (r : Row) : K :=
  dot ((coefficients b q).drop (8*q.skip)) ((r.active.flatMap words).map b.embed)

theorem no_truncation {q : Query K} {r : Row} (b : Basis K) (shape : q.Shape)
    (full : Full q r) :
    ((coefficients b q).drop (8*q.skip)).length =
      ((r.active.flatMap words).map b.embed).length := by
  have block : q.skip + r.active.length = q.kind.blocks := ((padding_iff ..).mpr full).1
  have len : (coefficients b q).length = 8 * q.kind.blocks := by
    have h := shape.2.2
    unfold coefficients
    cases e : q.kind with
    | initial =>
      simp only [e] at h
      simp [weights_len, h, Kind.blocks]
    | subsequent =>
      simp only [e] at h
      have ex (as : List K) : (as.flatMap (expand b.u b.v)).length = 3*as.length := by
        induction as with
        | nil => rfl
        | cons a as ih =>
          rw [List.flatMap_cons, List.length_append, ih, List.length_cons,
              Nat.mul_succ, Nat.add_comm]
          rfl
      rw [ex, weights_len, h.2]
      rfl
  rw [List.length_drop, len, List.length_map, words_length]
  omega

private theorem omit_zeros (n : Nat) (ws xs : List K) :
    dot (ws.drop n) xs = dot ws (List.replicate n 0 ++ xs) := by
  induction n generalizing ws with
  | zero => rfl
  | succ n ih =>
    cases ws with
    | nil => simp [dot]
    | cons a ws => simp [List.replicate_succ, dot, ih]

theorem projected {q : Query K} {r : Row} (b : Basis K) (shape : q.Shape)
    (full : Full q r) : projection b q r = directValue b q r := by
  have length : (((image q r).flatMap words).map b.embed).length = 8 * q.kind.blocks := by
    rw [List.length_map, words_length, full.1]
  have whole : projection b q r =
      dot (coefficients b q) (((image q r).flatMap words).map b.embed) := by
    rw [projection, omit_zeros, all_words, List.map_append, List.map_replicate, b.zero]
  rw [whole]
  have h := shape.2.2
  unfold directValue coefficients
  cases e : q.kind with
  | initial =>
    simp only [e] at length h
    apply initial_projection
    rw [weights_len, h, length]
    rfl
  | subsequent =>
    rw [e] at length
    let xs := ((image q r).flatMap words).map b.embed
    have len : xs.length % 3 = 0 := by unfold xs; rw [length]; rfl
    have id := extension_projection b.u b.v q.alphas (triples xs)
    rw [triples_exact xs len] at id
    exact id

abbrev Index (q : Query K) := Fin q.positions.length

def folded (b : Basis K) (q : Query K) (w : Witness) (i : Index q) : K :=
  directValue b q (w.rows (q.positions.get i))

/-- Group weights by actual position. The original query indices are
retained even if the same position is requested repeatedly. -/
def accumulated (b : Basis K) (q : Query K) (w : Witness) (coeff : Index q → K) : K :=
  ∑ j ∈ q.positions.toFinset,
    (∑ i, if q.positions.get i = j then coeff i else 0) * projection b q (w.rows j)

def individual (b : Basis K) (q : Query K) (w : Witness) (expected : Index q → K) : Prop :=
  ∀ i, projection b q (w.rows (q.positions.get i)) = expected i

theorem batched_iff (b : Basis K) (q : Query K) (w : Witness) (coeff : Index q → K)
    (supplied : K) :
    Gates q w ∧ accumulated b q w coeff = supplied ↔
    Direct q w ∧ (∑ i, coeff i * folded b q w i) = supplied := by
  rw [gates_iff]
  refine and_congr_right fun g => ?_
  unfold accumulated
  simp only [Finset.sum_mul]
  rw [Finset.sum_comm]
  have same (i : Index q) : (∑ j ∈ q.positions.toFinset,
      (if q.positions.get i = j then coeff i else 0) * projection b q (w.rows j)) =
      coeff i * folded b q w i := by
    have mem := List.get_mem q.positions i
    rw [folded, ← projected b g.1 (g.2.1 _ mem)]
    simp [ite_mul]
  simp only [same]

theorem individual_iff (b : Basis K) (q : Query K) (w : Witness)
    (expected : Index q → K) :
    Gates q w ∧ individual b q w expected ↔
    Direct q w ∧ ∀ i, folded b q w i = expected i := by
  rw [gates_iff]
  refine and_congr_right fun g => forall_congr' fun i => ?_
  rw [folded, projected b g.1 (g.2.1 _ (List.get_mem q.positions i))]

end Arithmetic

end RecursiveV3.Circuit
