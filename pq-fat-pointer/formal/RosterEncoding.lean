module

public import FlatStatement
public import RosterConformance

/-!
# Typed roster admission and its wire representation

The application definition uses finite positions and exact key strings.
Here it meets the parser contract on the public bytes. Unauthenticated
hints and the proof suffix remain explicitly outside the decision.
-/

@[expose] public section
namespace FlatSpec
variable (s : Statement) (r : Roster s) (tail : Bytes)

private theorem field {n : Nat} (offset : Nat) (pre : Bytes) (x : Unsigned n)
    (rest : Bytes) (h : pre.length = offset) :
    RosterSpec.read (pre ++ (littleEndian n x.val ++ rest)) offset n = x.val := by
  rw [RosterSpec.read, ← h, List.drop_left,
    List.take_append_of_le_length (by simp), List.take_of_length_le (by simp)]
  exact littleEndian_read x.isLt

theorem voteWire_bytes (v : Vote) :
    (voteWire v).val = v.namespaceId.val ++ (v.tfcHash.val ++
      (littleEndian 8 v.height.val ++ littleEndian 4 v.round.val)) := rfl

theorem statement_bytes :
    s.encode = (voteWire s.vote).val ++ (littleEndian 2 s.seats.val ++
      (s.bitmap.val ++ s.rosterRoot.val)) := rfl

theorem seats_eq :
    (RosterSpec.input s.encode tail).seats = s.seats.val := by
  rw [statement_bytes]
  exact field 76 (voteWire s.vote).val s.seats _ (voteWire s.vote).property

theorem height_eq :
    (RosterSpec.input s.encode tail).height = s.vote.height.val := by
  rw [statement_bytes, voteWire_bytes]
  simp only [List.append_assoc]
  have h := field 64 (s.vote.namespaceId.val ++ s.vote.tfcHash.val) s.vote.height
    (littleEndian 4 s.vote.round.val ++ (littleEndian 2 s.seats.val ++
       (s.bitmap.val ++ s.rosterRoot.val))) (by simp [s.vote.namespaceId.property, s.vote.tfcHash.property])
  rw [List.append_assoc] at h
  exact h

theorem precommit_eq :
    (RosterSpec.input s.encode tail).precommit = s.vote.round.val.testBit 31 := by
  rw [statement_bytes, voteWire_bytes]
  simp only [List.append_assoc]
  have h := field 72 (s.vote.namespaceId.val ++ s.vote.tfcHash.val ++
    littleEndian 8 s.vote.height.val) s.vote.round
    (littleEndian 2 s.seats.val ++ (s.bitmap.val ++ s.rosterRoot.val))
    (by simp [s.vote.namespaceId.property, s.vote.tfcHash.property])
  simp only [List.append_assoc] at h
  exact congrArg (fun x => Nat.testBit x 31) h

theorem bit_eq (i : Nat) (hi : i < 1024) :
    FlatRoster.selected (RosterSpec.input s.encode tail) i = s.selected i := by
  rw [← RosterReference.marked_eq s.encode tail i hi]
  have h : s.encode.drop 78 = s.bitmap.val ++ s.rosterRoot.val := by
    rw [statement_bytes, ← List.append_assoc]
    have size : ((voteWire s.vote).val ++ littleEndian 2 s.seats.val).length = 78 := by
      simp [(voteWire s.vote).property]
    exact size ▸ List.drop_left
  have eq := List.getElem?_drop (xs := s.encode) (i := 78) (j := i / 8)
  rw [h, List.getElem?_append_left (by rw [s.bitmap.property]; omega)] at eq
  simp only [RosterReference.marked, Statement.selected, List.getD_eq_getElem?_getD, ← eq]

/-- Each disclosed row has fixed width, including each unselected row. -/
theorem roster_length : (rosterBytes r).length = 52 * s.seats.val := by
  rw [rosterBytes, List.length_flatten, List.map_ofFn, List.sum_ofFn]
  simp only [Function.comp_apply, (memberWire _).property]
  simp [Nat.mul_comm]

private theorem skip {n : Nat} (head : Octets n) (rest : Bytes) :
    (head.val ++ rest).drop n = rest := by
  have h := List.drop_left (l₁ := head.val) (l₂ := rest)
  rwa [head.property] at h

private theorem take {n : Nat} (head : Octets n) (rest : Bytes) :
    (head.val ++ rest).take n = head.val := by
  have h := List.take_left (l₁ := head.val) (l₂ := rest)
  rwa [head.property] at h

private theorem split_row {n : Nat} (entries : Fin n → Octets 52)
    (i : Fin n) (rest : Bytes) :
    ∃ after, ((List.ofFn fun j => (entries j).val).flatten ++ rest).drop (52 * i.val) =
      (entries i).val ++ after := by
  induction n with
  | zero => exact Fin.elim0 i
  | succ n ih =>
    rw [List.ofFn_succ, List.flatten_cons, List.append_assoc]
    cases i using Fin.cases with
    | zero => simp
    | succ i =>
      rw [Fin.val_succ, Nat.mul_succ, Nat.add_comm,
          ← List.drop_drop, skip (entries 0)]
      exact ih (fun j => entries j.succ) i

theorem key_eq (i : Fin s.seats.val) :
    (RosterSpec.input s.encode (rosterBytes r ++ tail)).key i.val =
      RosterSpec.le (r i).key.val := by
  obtain ⟨after, h⟩ := split_row (fun j => memberWire (r j)) i tail
  change RosterSpec.le (((rosterBytes r ++ tail).drop (52 * i.val)).take 48) = _
  change (rosterBytes r ++ tail).drop (52 * i.val) =
    ((r i).key.val ++ littleEndian 4 (r i).stake.val) ++ after at h
  rw [h, List.append_assoc, take (r i).key]

theorem stake_eq (i : Fin s.seats.val) :
    ((RosterSpec.input s.encode (rosterBytes r ++ tail)).stake i.val).val =
      (r i).stake.val := by
  obtain ⟨after, h⟩ := split_row (fun j => memberWire (r j)) i tail
  change (rosterBytes r ++ tail).drop (52 * i.val) =
    ((r i).key.val ++ littleEndian 4 (r i).stake.val) ++ after at h
  have eq : RosterSpec.read (rosterBytes r ++ tail) (52*i.val + 48) 4 = (r i).stake.val := by
    rw [RosterSpec.read, ← List.drop_drop, h, List.append_assoc]
    exact field 48 (r i).key.val (r i).stake after (r i).key.property
  simp only [RosterSpec.input, Fin.ofNat, eq, Nat.mod_eq_of_lt (show (r i).stake.val < 2^32 from
    (r i).stake.isLt)]

/-- The two ways of computing the total range over the same positions. -/
theorem total_eq :
    FlatRoster.total (RosterSpec.input s.encode (rosterBytes r ++ tail)) =
      totalStake r := by
  unfold FlatRoster.total totalStake
  rw [seats_eq, Finset.sum_fin_eq_sum_range]
  refine Finset.sum_congr rfl fun i hi => ?_
  have h := Finset.mem_range.mp hi
  rw [dite_eq_left h]
  exact stake_eq s r tail ⟨i, h⟩

theorem signed_eq (cap : s.seats.val ≤ 1024) :
    FlatRoster.signed (RosterSpec.input s.encode (rosterBytes r ++ tail)) =
      signedStake r := by
  unfold FlatRoster.signed FlatRoster.signers signedStake Statement.signers
  rw [Finset.sum_filter, Finset.sum_filter, seats_eq, Finset.sum_fin_eq_sum_range]
  refine Finset.sum_congr rfl fun i hi => ?_
  have h := Finset.mem_range.mp hi
  rw [dite_eq_left h, bit_eq _ _ _ (h.trans_le cap)]
  simp only [stake_eq s r tail ⟨i, h⟩]

theorem count_eq (cap : s.seats.val ≤ 1024) :
    (FlatRoster.signers (RosterSpec.input s.encode tail)).card = s.signers.card := by
  unfold FlatRoster.signers Statement.signers
  rw [Finset.card_filter, Finset.card_filter, seats_eq, Finset.sum_fin_eq_sum_range]
  refine Finset.sum_congr rfl fun i hi => ?_
  have h := Finset.mem_range.mp hi
  rw [dite_eq_left h, bit_eq _ _ _ (h.trans_le cap)]

theorem key_iff (i j : Fin s.seats.val) :
    (RosterSpec.input s.encode (rosterBytes r ++ tail)).key i.val =
    (RosterSpec.input s.encode (rosterBytes r ++ tail)).key j.val ↔ (r i).key = (r j).key := by
  rw [key_eq, key_eq, RosterSpec.le_injective
    ((r i).key.property.trans (r j).key.property.symm)]
  exact Subtype.ext_iff.symm

theorem valid_iff :
    FlatRoster.Valid (RosterSpec.input s.encode (rosterBytes r ++ tail)) ↔ Admissible s r := by
  let p := rosterBytes r ++ tail
  have size := seats_eq s p
  constructor
  · intro h
    have cap : s.seats.val ≤ 1024 := size ▸ h.cap
    refine ⟨⟨?_, ?_⟩, ⟨?_, cap⟩, ?_, ?_, ?_, ?_⟩
    · rw [← height_eq s p]
      exact Nat.ne_of_gt h.nonGenesis
    · rw [← precommit_eq s p]
      exact h.precommit
    · rw [← size]
      exact h.positive
    · intro i hi bi
      rw [← bit_eq s p i hi] at bi
      exact size ▸ h.inRange i bi
    · intro i
      rw [← stake_eq s r tail i]
      exact h.stakePos i.val (by rw [size]; exact i.isLt)
    · intro i j eq
      apply Fin.ext
      exact h.unique _ (by rw [size]; exact i.isLt) _ (by rw [size]; exact j.isLt)
        ((key_iff s r tail i j).mpr eq)
    · rw [← total_eq s r tail, ← signed_eq s r tail cap]
      exact h.strict
  · intro h
    refine ⟨?_, ?_, ?_, ?_, ?_, ?_, ?_, ?_⟩
    · rw [size]; exact h.size.1
    · rw [size]; exact h.size.2
    · rw [precommit_eq]; exact h.vote.2
    · rw [height_eq]; exact Nat.pos_of_ne_zero h.vote.1
    · intro i bi
      have hi : i < 1024 := of_decide_eq_true (Bool.and_eq_true_iff.mp bi).1
      rw [bit_eq s _ i hi] at bi
      rw [size]
      exact h.highBits i hi bi
    · intro i hi
      rw [size] at hi
      exact (stake_eq s r tail ⟨i, hi⟩).symm ▸ h.positive ⟨i, hi⟩
    · intro i hi j hj eq
      rw [size] at hi hj
      exact congrArg Fin.val (h.distinct ((key_iff s r tail ⟨i, hi⟩ ⟨j, hj⟩).mp eq))
    · rw [total_eq, signed_eq _ _ _ h.size.2]
      exact h.quorum

/-- The typed rules allow exactly the wire inputs admitted by the pilot.
    Arbitrary suffix bytes can follow the rows. They must contain space
    for all hint slots and fit within the envelope. -/
theorem admits_iff (used : Nat) :
    RosterSpec.Admits s.encode (rosterBytes r ++ tail) used ↔
    Admissible s r ∧
    used = 52 * s.seats.val + 80 * s.signers.card ∧
    80 * s.signers.card ≤ tail.length ∧ 52 * s.seats.val + tail.length ≤ 1048576 := by
  rw [RosterSpec.Admits, valid_iff, seats_eq, List.length_append, roster_length]
  constructor
  · rintro ⟨_, len, valid, eq, fit⟩
    rw [count_eq _ _ valid.size.2] at eq
    exact ⟨valid, eq, by omega, len⟩
  · rintro ⟨valid, eq, present, len⟩
    rw [count_eq _ _ valid.size.2]
    exact ⟨s.encode_length, len, valid, eq, by omega⟩

private theorem split_fields (p : Bytes) (n : Nat) (h : 52*n ≤ p.length) :
    ∃ (rows : Fin n → Member) (rest : Bytes),
      p = (List.ofFn fun i => (memberWire (rows i)).val).flatten ++ rest := by
  induction n generalizing p with
  | zero => exact ⟨Fin.elim0, p, by simp⟩
  | succ n ih =>
    let head : Octets 52 := ⟨p.take 52, by rw [List.length_take]; omega⟩
    obtain ⟨rows, rest, eq⟩ := ih (p.drop 52) (by rw [List.length_drop]; omega)
    refine ⟨Fin.cases (memberWire.symm head) rows, rest, ?_⟩
    simp only [List.ofFn_succ, Fin.cases_zero, Fin.cases_succ,
      Equiv.apply_symm_apply, List.flatten_cons, List.append_assoc]
    rw [← eq]
    exact (List.take_append_drop 52 p).symm

/-- There is only one typed interpretation of the roster prefix. -/
theorem roster_unique {a b : Roster s} {xs ys : Bytes}
    (h : rosterBytes a ++ xs = rosterBytes b ++ ys) : a = b ∧ xs = ys := by
  have eq : a = b := by
    funext i
    have hk := key_eq s a xs i
    have hw := stake_eq s a xs i
    rw [h, key_eq] at hk
    rw [h, stake_eq] at hw
    have keys : (a i).key = (b i).key :=
      Subtype.ext ((RosterSpec.le_injective
        ((a i).key.property.trans (b i).key.property.symm)).mp hk.symm)
    have stakes : (a i).stake = (b i).stake := Fin.ext hw.symm
    have ext : ∀ x y : Member, x.key = y.key → x.stake = y.stake → x = y := by
      rintro ⟨k, w⟩ ⟨k', w'⟩ rfl rfl
      rfl
    exact ext _ _ keys stakes
  subst b
  exact ⟨rfl, List.append_cancel_left h⟩

/-- Meaning of a successful admission on arbitrary bytes. This direction
    also proves the presence of *every* field read by the total decoders. -/
theorem decode_admission (statement proof : Bytes) (used : Nat) :
    RosterSpec.Admits statement proof used ↔
      ∃ (st : Statement) (rows : Roster st) (rest : Bytes),
        statement = st.encode ∧ proof = rosterBytes rows ++ rest ∧
        Admissible st rows ∧ used = 52 * st.seats.val + 80 * st.signers.card ∧
        80 * st.signers.card ≤ rest.length ∧ proof.length ≤ 1048576 := by
  constructor
  · intro h
    let st := statementWire.symm ⟨statement, h.1⟩
    have he : statement = st.encode := by
      unfold Statement.encode st
      rw [Equiv.apply_symm_apply]
    have room : 52 * st.seats.val ≤ proof.length := by
      have z := h.2.2.2.1
      rw [he, seats_eq] at z
      have := h.2.2.2.2
      omega
    obtain ⟨rows, rest, eq⟩ := split_fields proof st.seats.val room
    change proof = rosterBytes (s := st) rows ++ rest at eq
    have ha := h
    rw [he, eq, admits_iff] at ha
    exact ⟨st, rows, rest, he, eq, ha.1, ha.2.1, ha.2.2.1, h.2.1⟩
  · rintro ⟨st, rows, rest, rfl, rfl, adm, eq, slots, cap⟩
    rw [List.length_append, roster_length] at cap
    exact (admits_iff st rows rest used).mpr ⟨adm, eq, slots, cap⟩

/-- Admission alone is insensitive to any change of eligible vote,
    claimed commitment or tail contents at the same length. This is a
    statement about results, with no claim about memory access patterns.
    The complete witness checks the commitment and each selected signature. -/
theorem admission_unchanged (v v' : Vote) (same : v.wellFormed ↔ v'.wellFormed)
    (n : Unsigned 2) (bitmap : Octets 128) (root root' : Octets 32)
    (rows : Fin n.val → Member) (xs ys : Bytes) (length : xs.length = ys.length) :
    let a : Statement := ⟨v, n, bitmap, root⟩
    let b : Statement := ⟨v', n, bitmap, root'⟩
    RosterReference.check a.encode (rosterBytes (s := a) rows ++ xs) =
      RosterReference.check b.encode (rosterBytes (s := b) rows ++ ys) := by
  intro a b
  have equivalent : Admissible a rows ↔ Admissible b rows := by
    constructor
    · intro h
      exact ⟨same.mp h.vote, h.size, h.highBits, h.positive, h.distinct, h.quorum⟩
    · intro h
      exact ⟨same.mpr h.vote, h.size, h.highBits, h.positive, h.distinct, h.quorum⟩
  apply Option.ext
  intro used
  rw [RosterReference.check_iff, RosterReference.check_iff,
    admits_iff, admits_iff, equivalent, length]
  rfl


/-- A returned roster is the exact encoding of an admissible typed roster.
    The second slice accounts for precisely the marked positions. The last
    slice may be empty. No checks of hint or body contents are implicit. -/
theorem parts_iff (s p rows hints body : Bytes) :
    RosterSpec.Parts s p rows hints body ↔
      ∃ (st : Statement) (r : Roster st),
        s = st.encode ∧ rows = rosterBytes r ∧ Admissible st r ∧
        hints.length = 80 * st.signers.card ∧
        p = rows ++ hints ++ body ∧ p.length ≤ 1048576 := by
  constructor
  · rintro ⟨pass, width, parts⟩
    obtain ⟨st, members, rest, rfl, raw, valid, consumed, _, cap⟩ :=
      (decode_admission ..).mp pass
    rw [seats_eq] at width
    have exactRows : rows = rosterBytes members := by
      have eq := parts.symm.trans raw
      rw [List.append_assoc] at eq
      have size : rows.length = (rosterBytes members).length := by
        rw [roster_length, width]
      have take := congrArg (List.take rows.length) eq
      rw [List.take_left] at take
      rw [size, List.take_left] at take
      exact take
    exact ⟨st, members, rfl, exactRows, valid, by omega, parts, cap⟩
  · rintro ⟨st, members, rfl, rfl, valid, slots, rfl, cap⟩
    refine ⟨(decode_admission ..).mpr ?_, ?_, rfl⟩
    · refine ⟨st, members, hints ++ body, rfl, List.append_assoc .., valid, ?_, ?_, cap⟩
      · rw [roster_length, slots]
      · rw [List.length_append, slots]; omega
    · rw [seats_eq, roster_length]

end FlatSpec
