module

public import RosterReference
public import RosterSpec

/-! Correspondence for the flat statement and roster prefix, on all byte lists. -/

@[expose] public section
namespace RosterReference
open RosterSpec

private theorem little_eq (bs : List UInt8) : little bs = le bs := by
  unfold little
  induction bs with
  | nil => rfl
  | cons b bs ih => rw [List.foldr_cons, ih, le, Nat.mul_comm, Nat.add_comm]

private theorem le_bit (bs : List UInt8) (k j : Nat) (hj : j < 8) :
    (le bs).testBit (8 * k + j) = (bs.getD k 0).toNat.testBit j := by
  induction bs generalizing k with
  | nil => simp [le]
  | cons b bs ih =>
    rw [le, Nat.add_comm]
    change (2 ^ 8 * le bs + b.toNat).testBit _ = _
    rw [Nat.testBit_two_pow_mul_add _ b.toNat_lt]
    cases k with
    | zero => simp [hj]
    | succ k =>
      rw [ite_eq_right (by omega), show 8 * (k + 1) + j - 8 = 8 * k + j by omega,
        List.getD_cons_succ, ih]

private theorem word_bit (bs : List UInt8) (offset j : Nat) (hj : j < 32) :
    (RosterSpec.read bs offset 4).testBit j =
      (bs.getD (offset + j / 8) 0).toNat.testBit (j % 8) := by
  have h := le_bit ((bs.drop offset).take 4) (j / 8) (j % 8) (by omega)
  rw [show 8 * (j / 8) + j % 8 = j by omega] at h
  simpa only [RosterSpec.read, List.getD_eq_getElem?_getD, List.getElem?_take, List.getElem?_drop,
    ite_eq_left (show j / 8 < 4 by omega)] using h

private theorem word_val (bs : List UInt8) (offset : Nat) :
    (Fin.ofNat (2 ^ 32) (RosterSpec.read bs offset 4)).val = RosterSpec.read bs offset 4 := by
  rw [Fin.val_ofNat, Nat.mod_eq_of_lt (show RosterSpec.read bs offset 4 < 2 ^ 32 from read_lt bs offset 4)]

/-- Every addressable bit agrees with 32-bit word selection, including
    the transitions between words and the last bit of the bitmap. -/
theorem marked_eq (s p : List UInt8) (i : Nat) (hi : i < 1024) :
    marked s i = FlatRoster.selected (input s p) i := by
  simp only [marked, FlatRoster.selected, decide_eq_true hi, Bool.true_and, input, word_val]
  rw [word_bit _ _ _ (by omega), show 78 + 4 * (i / 32) + i % 32 / 8 = 78 + i / 8 by omega,
    show i % 32 % 8 = i % 8 by omega]

private theorem clearAfter_iff (s p : List UInt8) (n : Nat) :
    clearAfter s n = true ↔ ∀ i, FlatRoster.selected (input s p) i = true → i < n := by
  simp only [clearAfter, List.all_eq_true, List.mem_range'_1, Bool.not_eq_true',
    Bool.eq_false_iff]
  constructor
  · intro h i sel
    have hi : i < 1024 := by
      simp only [FlatRoster.selected, Bool.and_eq_true, decide_eq_true_eq] at sel
      exact sel.1
    by_contra hn
    exact h i ⟨by omega, by omega⟩ ((marked_eq s p i hi).trans sel)
  · intro h i hi sel
    have := h i ((marked_eq s p i (by omega)).symm.trans sel)
    omega

/-- The specification's fields at position `i`, retaining the raw key
    bytes until the row region is known to be complete. -/
private def expected (s p : List UInt8) (i : Nat) : Row :=
  { key := (p.drop (52 * i)).take 48
    stake := ((input s p).stake i).val
    signer := FlatRoster.selected (input s p) i }

private theorem rows_eq (s p : List UInt8) (n start : Nat) (cap : start + n ≤ 1024) :
    rows s start (p.drop (52 * start)) n = (List.range' start n).map (expected s p) := by
  induction n generalizing start with
  | zero => rfl
  | succ n ih =>
    rw [rows, List.range'_succ, List.map_cons, List.drop_drop, List.drop_drop,
      ← Nat.mul_succ, ih _ (by omega), marked_eq s p start (by omega), little_eq]
    simp only [expected, input, word_val]
    rfl

private theorem keys_iff (s p : List UInt8) (n : Nat) (room : 52 * n ≤ p.length) :
    (((List.range n).map (expected s p)).map Row.key).Nodup ↔
      ∀ i < n, ∀ j < n, (input s p).key i = (input s p).key j → i = j := by
  have len (i : Nat) (hi : i < n) : ((p.drop (52 * i)).take 48).length = 48 := by
    rw [List.length_take, List.length_drop]
    omega
  rw [List.map_map, List.nodup_map_iff_inj_on List.nodup_range]
  simp only [List.mem_range, Function.comp_apply, expected, input, RosterSpec.read]
  apply forall_congr'
  intro i
  apply forall_congr'
  intro hi
  apply forall_congr'
  intro j
  apply forall_congr'
  intro hj
  rw [le_injective ((len i hi).trans (len j hj).symm)]

private theorem admitRows_iff (s p : List UInt8) (used : Nat)
    (cap : (input s p).seats ≤ 1024) (room : 52 * (input s p).seats ≤ p.length) :
    let r := input s p
    let stop := 52 * r.seats + 80 * (FlatRoster.signers r).card
    admitRows (rows s 0 p r.seats) p.length = some used ↔
      ((∀ i < r.seats, 0 < (r.stake i).val) ∧
       (∀ i < r.seats, ∀ j < r.seats, r.key i = r.key j → i = j)) ∧
      (2 * FlatRoster.total r < 3 * FlatRoster.signed r ∧ stop ≤ p.length) ∧
      stop = used := by
  intro r stop
  let entries := (List.range r.seats).map (expected s p)
  have decoded : rows s 0 p r.seats = entries := by
    simpa only [Nat.mul_zero, List.drop_zero, ← List.range_eq_range'] using
      rows_eq s p r.seats 0 (by simpa using cap)
  have total : (entries.map Row.stake).sum = FlatRoster.total r := by
    unfold entries
    rw [List.map_map, ← List.sum_toFinset _ List.nodup_range, List.toFinset_range]
    rfl
  have signed : ((entries.filter Row.signer).map Row.stake).sum = FlatRoster.signed r := by
    unfold entries
    rw [List.filter_map, List.map_map, ← List.sum_toFinset _ (List.nodup_range.filter _),
      List.toFinset_filter, List.toFinset_range]
    rfl
  have count : (entries.filter Row.signer).length = (FlatRoster.signers r).card := by
    unfold entries
    rw [List.filter_map, List.length_map, ← List.toFinset_card_of_nodup (List.nodup_range.filter _),
      List.toFinset_filter, List.toFinset_range]
    rfl
  have size : entries.length = r.seats := by simp [entries]
  rw [decoded]
  simp only [admitRows, Option.ite_none_right_eq_some, Option.some.injEq, total, signed,
    size, count]
  unfold entries
  rw [keys_iff s p r.seats room]
  simp only [List.all_map, List.all_eq_true, List.mem_range, Function.comp_apply,
    decide_eq_true_eq]
  rfl

/-- For arbitrary byte strings, success is equivalent to admission at the
    exact offset the reference returns. No assumptions on either input. -/
theorem check_iff (statement proof : List UInt8) (used : Nat) :
    check statement proof = some used ↔ Admits statement proof used := by
  let r := input statement proof
  have seats : little ((statement.drop 76).take 2) = r.seats := little_eq _
  have height : little ((statement.drop 64).take 8) = r.height := little_eq _
  have phase : (statement.getD 75 0).toNat.testBit 7 = r.precommit :=
    (word_bit statement 72 31 (by decide)).symm
  simp only [check, seats, height, phase, clearAfter_iff statement proof,
    Option.ite_none_right_eq_some]
  constructor
  · rintro ⟨⟨len, limit⟩, ⟨pos, cap, room, ht, vote, clean⟩, ok⟩
    obtain ⟨⟨stakes, keys⟩, ⟨strict, fits⟩, endpos⟩ :=
      (admitRows_iff statement proof used cap room).mp ok
    exact ⟨len, limit, ⟨pos, cap, vote, ht, clean, stakes, keys, strict⟩,
      endpos.symm, endpos ▸ fits⟩
  · rintro ⟨len, limit, valid, endpos, fits⟩
    have room : 52 * (input statement proof).seats ≤ proof.length := by omega
    exact ⟨⟨len, limit⟩, ⟨valid.positive, valid.cap, room, valid.nonGenesis,
      valid.precommit, valid.inRange⟩,
      (admitRows_iff statement proof used valid.cap room).mpr
        ⟨⟨valid.stakePos, valid.unique⟩, ⟨valid.strict, endpos ▸ fits⟩, endpos.symm⟩⟩

/-- Rejection excludes every possible consumed length. -/
theorem check_none_iff (statement proof : List UInt8) :
    check statement proof = none ↔ ¬ ∃ used, Admits statement proof used := by
  simp only [Option.eq_none_iff_forall_not_mem, Option.mem_def, check_iff, not_exists]

theorem roster_width (s : List UInt8) :
    little ((s.drop 76).take 2) = read s 76 2 := little_eq _

/-- A split uses exactly the original bytes without inserting, dropping
    or reordering any region. -/
theorem admit_iff (s p rows hints body : List UInt8) :
    admit s p = some (rows, hints, body) ↔ Parts s p rows hints body := by
  have width : little ((s.drop 76).take 2) = (input s p).seats := roster_width s
  rw [admit, width, Option.map_eq_some_iff]
  constructor
  · rintro ⟨k, ok, eq⟩
    have valid := (check_iff ..).mp ok
    let n := 52 * (input s p).seats
    have bound : n ≤ k := by
      unfold n
      exact valid.2.2.2.1.symm ▸ Nat.le_add_right _ _
    have fit := valid.2.2.2.2
    have lhs : (p.take n).length = n := by rw [List.length_take]; omega
    have rhs : ((p.drop n).take (k - n)).length = k - n := by
      rw [List.length_take, List.length_drop]
      omega
    have restore : p = p.take n ++ (p.drop n).take (k-n) ++ p.drop k := by
      conv => rhs; rw [List.append_assoc]
      have drop : p.drop k = (p.drop n).drop (k-n) := by
        rw [List.drop_drop, Nat.add_sub_of_le bound]
      rw [drop, List.take_append_drop, List.take_append_drop]
    change (p.take n, (p.drop n).take (k-n), p.drop k) = (rows, hints, body) at eq
    obtain ⟨rfl, rfl, rfl⟩ := Prod.mk.inj eq |>.imp_right Prod.mk.inj
    refine ⟨?_, lhs, restore⟩
    rwa [lhs, rhs, Nat.add_sub_of_le bound]
  · rintro ⟨valid, n, same⟩
    refine ⟨_, (check_iff ..).mpr valid, ?_⟩
    dsimp only
    rw [← n, same, Nat.add_sub_cancel_left]
    rw [← List.length_append, List.drop_left, List.append_assoc,
        List.take_left, List.drop_left, List.take_left]

theorem admit_none_iff (s p : List UInt8) :
    admit s p = none ↔ ¬ ∃ k, Admits s p k := by
  rw [admit, Option.map_eq_none_iff, check_none_iff]

end RosterReference
