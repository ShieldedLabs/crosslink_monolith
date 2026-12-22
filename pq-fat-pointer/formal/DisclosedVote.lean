module

public import WitnessEncoding
public import FlatContract
public import FlatTrace

/-!
# Exact byte decision on a public statement and disclosed witness

This is the auxiliary batch representation used by the pinned application
fixtures. The result quantifies over arbitrary finite byte strings. No batch
file, file system or bincode implementation is trusted by that theorem.
A compact proof has a different, still open, contract.
-/

@[expose] public section
namespace FlatSpec.Disclosed

abbrev Row := Member × Option Signature

/-- The member encoding already includes exactly 48 key bytes and 4 stake
    bytes. The row records the key length and tags a missing or present
    signature. A present signature has an additional 8-byte length. -/
def row : Codec Row :=
  (Codec.marked (littleEndian 8 48) (Codec.field memberWire)).pair
    (Codec.marked (littleEndian 8 6656) (Codec.field (octets 6656))).optional

theorem row_bytes (m : Member) (σ : Option Signature) :
    row.encode (m, σ) =
      (littleEndian 8 48 ++ (memberWire m).val) ++
      match σ with
      | none => [0]
      | some sig => 1 :: (littleEndian 8 6656 ++ sig.val) := by
  cases σ <;> rfl

theorem row_length (m : Member) (σ : Option Signature) :
    (row.encode (m, σ)).length = 61 + if σ.isSome then 6664 else 0 := by
  rw [row_bytes]
  have hm := (memberWire m).property
  cases σ with
  | none => simp [hm]
  | some sig => simp [hm, sig.property]

variable (s : Statement)

def rows : Witness s ≃ (Fin s.seats.val → Row) where
  toFun w i := (w.roster i, w.signatureAt i)
  invFun f := ⟨fun i => (f i).1, fun i => (f i).2⟩
  left_inv _ := rfl
  right_inv _ := rfl

/-- The first 206 bytes repeat the vote, count and bitmap. The root is
    supplied by the separate public statement. The rows follow the 64-bit
    little-endian count in the same order as the committed roster. -/
def header : Bytes := s.encode.take 206 ++ littleEndian 8 s.seats.val

def batch : Codec (Witness s) :=
  Codec.marked (header s) ((row.vector s.seats.val).via (rows s))

theorem batch_bytes (w : Witness s) :
    (batch s).encode w =
      header s ++ (List.ofFn fun i => row.encode (w.roster i, w.signatureAt i)).flatten := by
  change header s ++ (row.vector _).encode (rows s w) = _
  rw [Codec.vector_encoding]
  rfl

theorem batch_length (w : Witness s) (ok : ValidFatPointer s w) :
    ((batch s).encode w).length = 214 + 61 * s.seats.val + 6664 * s.signers.card := by
  have len : (header s).length = 214 := by simp [header]
  have size : ∀ i : Fin s.seats.val,
      (row.encode (rows s w i)).length = 61 + if i ∈ s.signers then 6664 else 0 := by
    intro i
    change (row.encode (w.roster i, w.signatureAt i)).length = _
    simp only [row_length, ok.selected_iff i]
  change (header s ++ (row.vector _).encode (rows s w)).length = _
  rw [List.length_append, len, Codec.vector_length, Finset.sum_congr rfl (fun i _ => size i),
      Finset.sum_add_distrib, ← Finset.sum_filter]
  simp [Nat.mul_comm, Nat.add_assoc]

theorem batch_max (w : Witness s) (ok : ValidFatPointer s w) :
    ((batch s).encode w).length ≤ 6886614 := by
  have n := ok.admission.size.2
  have k : s.signers.card ≤ s.seats.val := by
    simpa using Finset.card_le_univ s.signers
  rw [batch_length s w ok]
  omega

/-- Bound the declared row count before constructing the vector parser. -/
def parse (data : Bytes) : Option (Witness s) :=
  if 1 ≤ s.seats.val ∧ s.seats.val ≤ 1024 then (batch s).complete data else none

theorem parse_iff (data : Bytes) (w : Witness s) :
    parse s data = some w ↔
      (1 ≤ s.seats.val ∧ s.seats.val ≤ 1024) ∧ data = (batch s).encode w := by
  unfold parse
  split <;> simp_all [Codec.complete_iff]

theorem no_suffix (w : Witness s) {rest : Bytes} (more : rest ≠ []) :
    parse s ((batch s).encode w ++ rest) = none := by
  unfold parse
  split
  · unfold Codec.complete
    rw [((batch s).law _ w rest).mpr rfl]
    cases rest <;> simp_all
  · rfl

/-- Decode both buffers. The dependent pair keeps a witness tied to its
    own statement even when the input bytes are arbitrary. -/
def decode (st data : Bytes) : Option ((s : Statement) × Witness s) := do
  let statement ← decodeStatement st
  let w ← parse statement data
  return ⟨statement, w⟩

theorem decode_exact (st data : Bytes) (w : Witness s) :
    decode st data = some ⟨s, w⟩ ↔
      st = s.encode ∧ (1 ≤ s.seats.val ∧ s.seats.val ≤ 1024) ∧ data = (batch s).encode w := by
  constructor
  · intro read
    unfold decode at read
    obtain ⟨t, ht, next⟩ := Option.bind_eq_some_iff.mp read
    obtain ⟨v, hv, final⟩ := Option.bind_eq_some_iff.mp next
    have same : (⟨t, v⟩ : (s : Statement) × Witness s) = ⟨s, w⟩ := Option.some.inj final
    cases same
    exact ⟨(decode_iff ..).mp ht, (parse_iff ..).mp hv⟩
  · rintro ⟨same, rest⟩
    unfold decode
    rw [(decode_iff ..).mpr same]
    simp [(parse_iff ..).mpr rest]

def check (st data : Bytes) : Bool :=
  (decode st data).any fun sample => checkWitness sample.1 sample.2

/-- Exactly one statement and one witness are recovered for each accepted
    pair of files. A valid witness also suffices for acceptance. -/
theorem check_iff (st data : Bytes) :
    check st data = true ↔
      ∃ (t : Statement) (w : Witness t),
        st = t.encode ∧ data = (batch t).encode w ∧ ValidFatPointer t w := by
  constructor
  · unfold check
    cases result : decode st data with
    | none => simp
    | some entry =>
      rcases entry with ⟨t, w⟩
      obtain ⟨statement, _, encoding⟩ := (decode_exact ..).mp result
      exact fun h => ⟨t, w, statement, encoding, (checkWitness_iff t w).mp h⟩
  · rintro ⟨t, w, statement, encoding, ok⟩
    have recovered := (decode_exact t st data w).mpr ⟨statement, ok.admission.size, encoding⟩
    simp [check, recovered, checkWitness_iff, ok]

/-- The application truth predicate used in the soundness experiment
    amounts to existence of an accepted byte-level witness. -/
theorem exists_iff (st : Bytes) :
    (∃ data, check st data = true) ↔ FlatContract.TrueBytes st := by
  constructor
  · rintro ⟨data, accept⟩
    obtain ⟨t, w, same, _, ok⟩ := (check_iff ..).mp accept
    exact ⟨t, same, w, ok⟩
  · rintro ⟨t, same, w, ok⟩
    exact ⟨(batch t).encode w, (check_iff ..).mpr ⟨t, w, same, rfl, ok⟩⟩

theorem trace_iff (st data : Bytes) :
    check st data = true ↔
      ∃ (t : Statement) (w : Witness t), st = t.encode ∧ data = (batch t).encode w ∧
        ∃! rs, (FlatTrace.program t w).Checks rs true := by
  simp only [check_iff, FlatTrace.unique_iff]

/-- Two file buffers identify at most one valid typed object. This does not
    assert that a public statement alone uniquely determines its witness. -/
theorem unique_iff (st data : Bytes) :
    check st data = true ↔
      ∃! x : (t : Statement) × Witness t, st = x.1.encode ∧
        data = (batch x.1).encode x.2 ∧ ValidFatPointer x.1 x.2 := by
  rw [check_iff]
  constructor
  · rintro ⟨t, w, hs, hd, ok⟩
    refine ⟨⟨t, w⟩, ⟨hs, hd, ok⟩, ?_⟩
    rintro ⟨u, v⟩ ⟨hu, hv, good⟩
    have left := (decode_exact t st data w).mpr ⟨hs, ok.admission.size, hd⟩
    have right := (decode_exact u st data v).mpr ⟨hu, good.admission.size, hv⟩
    exact Option.some.inj (right.symm.trans left)
  · rintro ⟨⟨t, w⟩, h, _⟩
    exact ⟨t, w, h⟩

theorem size_of_acceptance {st data : Bytes} (h : check st data = true) :
    st.length = 238 ∧ data.length ≤ 6886614 := by
  obtain ⟨t, w, rfl, rfl, ok⟩ := (check_iff ..).mp h
  exact ⟨t.encode_length, batch_max t w ok⟩

/-- The upper bound on the disclosed bytes is reached by an honest vote. -/
theorem full_nonempty :
    ∃ st data : Bytes, st.length = 238 ∧ data.length = 6886614 ∧ check st data = true := by
  obtain ⟨t, w, size, all, ok⟩ := valid_nonempty
  have valid := (checkWitness_iff ..).mp ok
  refine ⟨t.encode, (batch t).encode w, t.encode_length, ?_,
    (check_iff ..).mpr ⟨t, w, rfl, rfl, valid⟩⟩
  rw [batch_length t w valid, all, size]

/-- File I/O stays in the adapter. Once the two arrays exist, check their
    lengths before allocating the corresponding lists. -/
def checkArrays (st data : ByteArray) : Bool :=
  if st.size = 238 ∧ data.size ≤ 6886614 then check st.data.toList data.data.toList else false

theorem checkArrays_eq (st data : ByteArray) :
    checkArrays st data = check st.data.toList data.data.toList := by
  unfold checkArrays
  split
  · rfl
  · rename_i wrong
    symm
    apply Bool.eq_false_iff.mpr
    intro h
    exact wrong (by simpa only [Array.length_toList, ByteArray.size_data] using size_of_acceptance h)

theorem checkArrays_iff (st data : ByteArray) :
    checkArrays st data = true ↔
      ∃ (t : Statement) (w : Witness t),
        st.data.toList = t.encode ∧ data.data.toList = (batch t).encode w ∧ ValidFatPointer t w := by
  rw [checkArrays_eq, check_iff]

end FlatSpec.Disclosed
