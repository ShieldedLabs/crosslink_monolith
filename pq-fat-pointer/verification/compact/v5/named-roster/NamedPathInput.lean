module
public import NamedDecode
public import NamedRosterRead

@[expose] public section
namespace NamedRoster.PathInput
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open NamedRoster.Frame Compact.Portable.PathCount Compact.Portable.PathWords
open Compact.Portable.PathReader
open Compact.Portable

abbrev Native := core.result.Result PathVector.Paths RustPaths.Error
abbrev Decoded := Except RustPaths.Error (List Path)

def view : Native → Decoded
  | .Ok paths => .ok (PathVector.view paths)
  | .Err error => .error error

def expected (statement rows hints : Bytes) : Option Decoded :=
  if statement.length = 238 then
    let seats := low 2 (Decode.field statement 76 2)
    let marked := (List.range seats).filter (fun i => decide (Pilot.selected statement i))
    some (match reject seats rows.length hints.length marked.length with
      | none => .ok (model rows hints marked 0)
      | some error => .error error)
  else none

/-- Compose the extracted statement decoder with the native vector reader,
    keeping the ordinary bitmap format and native error order. -/
def read (statement rows hints : Slice U8) : Result (Option Native) := do
  let decoded ← RustDecode.statement statement
  match decoded with
  | none => ok none
  | some fields =>
    let seats ← lift (UScalar.cast .Usize fields.seats)
    let paths ← RustPaths.read_vec seats fields.bitmap rows hints
    ok (some paths)

theorem agrees (statement rows hints : Slice U8) :
    read statement rows hints ⦃ out => out.map view =
      expected (bytes statement) (bytes rows) (bytes hints) ⦄ := by
  unfold read
  apply spec_bind (Decode.statement statement)
  intro fields checked
  cases fields with
  | none =>
    have length : (bytes statement).length ≠ 238 := checked
    simpa [spec_ok, expected] using length
  | some fields =>
    obtain ⟨size, layout⟩ := checked
    apply spec_bind (UScalar.cast_inBounds_spec _ _ (by scalar_tac))
    intro seats count
    have declared : seats.val = low 2 (Decode.field (bytes statement) 76 2) := count.trans layout.seats
    apply spec_bind (PathVector.read seats fields.bitmap rows hints)
    intro paths compared
    simp only [spec_ok, Option.map_some, expected, size, ↓reduceIte, bytes_length]
    rw [← declared]
    by_cases cap : seats.val ≤ 1024
    · have order := Decode.marked_order (bytes statement) fields size layout seats.val cap
      rw [order] at compared
      cases rejected : reject seats.val rows.val.length hints.val.length
          ((List.range seats.val).filter (fun i => decide (Pilot.selected (bytes statement) i))).length with
      | none =>
        rw [rejected] at compared
        obtain ⟨out, eq, _, contents⟩ := compared
        simp [view, eq, contents]
      | some error =>
        rw [rejected] at compared
        simp [view, compared]
    · have large : 1024 < seats.val := by omega
      simp [reject, large] at compared ⊢
      simp [view, compared]

/-- Every decoded finalizer comes from the corresponding selected roster
    row. The hint order and any later rows do not affect this field. -/
theorem names (rows hints : Bytes) (indices : List Nat) (start : Nat) :
    (model rows hints indices start).map Path.finalizer =
      indices.map (fun i => some (digestWords (NamedRoster.finalizer rows i))) := by
  have one (i : Nat) : finalizerWords (rows.drop (88 * i)) =
      digestWords (NamedRoster.finalizer rows i) := by
    rw [← finalizer_prefix, finalizerWords, NamedRoster.finalizer, List.drop_take, List.drop_drop]
  rw [model, List.map_map]
  simp only [decode, one]
  change (indices.zipIdx start).map ((fun i => some (digestWords (NamedRoster.finalizer rows i))) ∘
    Prod.fst) = _
  rw [← List.map_map, List.zipIdx_map_fst]

/-- Interpreting a complete little-endian field preserves every byte. -/
private theorem low_injective (a b : Bytes) (width : Nat)
    (ha : a.length = width) (hb : b.length = width) (eq : low width a = low width b) : a = b := by
  apply List.ext_getElem (ha.trans hb.symm)
  intro i ia ib
  apply UInt8.toNat_inj.mp
  apply Nat.eq_of_testBit_eq
  intro j
  by_cases bit : j < 8
  · have e := congrArg (fun n : Nat => n.testBit (8*i + j)) eq
    have offset : (8*i+j)/8 = i := by omega
    have within : (8*i+j)%8 = j := by omega
    rw [Decode.low_bit _ width _ (by omega) (by omega),
      Decode.low_bit _ width _ (by omega) (by omega), offset, within] at e
    simpa [Pilot.byte, List.getElem?_eq_getElem ia, List.getElem?_eq_getElem ib] using e
  · have bound : 256 ≤ 2 ^ j := Nat.pow_le_pow_right (by decide : 0 < 2) (by omega : 8 ≤ j)
    rw [Nat.testBit_lt_two_pow (lt_of_lt_of_le a[i].toNat_lt bound),
      Nat.testBit_lt_two_pow (lt_of_lt_of_le b[i].toNat_lt bound)]

private theorem split_name (raw : Bytes) (full : raw.length = 32) :
    raw = raw.take 8 ++ (raw.drop 8).take 8 ++ (raw.drop 16).take 8 ++ (raw.drop 24).take 8 := by
  rw [List.take_of_length_le (by simp [full] : (raw.drop 24).length ≤ 8)]
  simp only [List.append_assoc]
  rw [show raw.drop 24 = (raw.drop 16).drop 8 by simp [List.drop_drop], List.take_append_drop]
  rw [show raw.drop 16 = (raw.drop 8).drop 8 by simp [List.drop_drop], List.take_append_drop]
  exact (List.take_append_drop 8 raw).symm

theorem name_words_injective (a b : Bytes) (ha : a.length = 32) (hb : b.length = 32)
    (eq : digestWords a = digestWords b) : a = b := by
  simp only [digestWords, List.cons.injEq, and_true] at eq
  have piece (offset : Nat) (fits : offset + 8 ≤ 32)
      (same : low 8 (a.drop offset) = low 8 (b.drop offset)) :
      (a.drop offset).take 8 = (b.drop offset).take 8 := by
    apply low_injective _ _ 8
    · simp only [List.length_take, List.length_drop, ha]
      omega
    · simp only [List.length_take, List.length_drop, hb]
      omega
    · have id_take (raw : Bytes) : (raw.take 8).take 8 = raw.take 8 := by
        rw [List.take_take]
        rfl
      let parse (raw : Bytes) := (BitVec.fromLEBytes (raw.map UInt8.toBitVec)).toNat
      change parse (((a.drop offset).take 8).take 8) = parse (((b.drop offset).take 8).take 8)
      rw [id_take, id_take]
      exact same
  have p0 := piece 0 (by decide) (by simpa using eq.1)
  have p8 := piece 8 (by decide) eq.2.1
  have p16 := piece 16 (by decide) eq.2.2.1
  have p24 := piece 24 (by decide) eq.2.2.2
  calc
    a = a.take 8 ++ (a.drop 8).take 8 ++ (a.drop 16).take 8 ++ (a.drop 24).take 8 := split_name a ha
    _ = b.take 8 ++ (b.drop 8).take 8 ++ (b.drop 16).take 8 ++ (b.drop 24).take 8 := by
      simpa using congrArg₂ List.append (congrArg₂ List.append (congrArg₂ List.append p0 p8) p16) p24
    _ = b := (split_name b hb).symm

theorem same_name_iff (rows : Bytes) (i j : Nat)
    (hi : 88 * (i + 1) ≤ rows.length) (hj : 88 * (j + 1) ≤ rows.length) :
    digestWords (NamedRoster.finalizer rows i) = digestWords (NamedRoster.finalizer rows j) ↔
      Pilot.sameFinalizer rows i j := by
  rw [NamedRoster.same_finalizer_iff rows i j hi hj]
  exact ⟨name_words_injective _ _ (NamedRoster.finalizer_length _ _ hi)
    (NamedRoster.finalizer_length _ _ hj), congrArg digestWords⟩

private theorem get_two (xs : Bytes) (i : Nat) (fits : i + 1 < xs.length) :
    Decode.field xs i 2 = [xs[i]'(by omega), xs[i + 1]] := by
  apply List.ext_getElem
  · simp only [Decode.field, List.length_take, List.length_drop, List.length_cons, List.length_nil]
    omega
  · intro j lhs rhs
    simp only [List.length_cons, List.length_nil] at rhs
    have small : j = 0 ∨ j = 1 := by omega
    rcases small with h | h <;> subst j <;>
      simp [Decode.field, List.getElem_take, List.getElem_drop]

theorem seats (raw : Bytes) (size : raw.length = 238) :
    low 2 (Decode.field raw 76 2) = Pilot.u16 raw 76 := by
  have pack (a b : BitVec 8) : (BitVec.fromLEBytes [a, b]).toNat = a.toNat + 256 * b.toNat := by
    simp only [BitVec.fromLEBytes]
    change (a.setWidth 16 ||| (((b.setWidth 8 ||| ((0#0).setWidth 8 <<< 8)).setWidth 16) <<< 8)).toNat = _
    have hi : b.toNat < 256 := b.isLt
    have lo : a.toNat < 256 := a.isLt
    have shifted : b.toNat <<< 8 < 65536 := by rw [Nat.shiftLeft_eq]; omega
    have extend (x : BitVec 8) : (x.setWidth 16).toNat = x.toNat :=
      BitVec.toNat_setWidth_of_le (by decide)
    have inner : b.setWidth 8 ||| ((0#0).setWidth 8 <<< 8) = b := by simp
    rw [inner, BitVec.toNat_or, BitVec.toNat_shiftLeft, extend, extend,
      Nat.mod_eq_of_lt shifted, Nat.or_comm, ← Nat.shiftLeft_add_eq_or_of_lt lo,
      Nat.shiftLeft_eq]
    omega
  rw [get_two _ _ (by omega)]
  simp [low, Pilot.u16, Pilot.byte, List.getElem?_eq_getElem (by omega : 76 < raw.length),
    List.getElem?_eq_getElem (by omega : 76 + 1 < raw.length)]
  change (BitVec.fromLEBytes [raw[76]'(by omega) |>.toBitVec, raw[77]'(by omega) |>.toBitVec]).toNat = _
  exact pack _ _

private theorem mark_count (raw : Bytes) (n : Nat) :
    ((List.range n).filter fun i => decide (Pilot.selected raw i)).length = Pilot.count raw n := by
  induction n with
  | zero => simp [Pilot.count]
  | succ n before =>
    rw [List.range_succ, List.filter_append, List.length_append, before]
    unfold Pilot.count
    rw [Finset.sum_range_succ]
    by_cases chosen : Pilot.selected raw n <;> simp [chosen]

private theorem positive_count {raw payload : Bytes} {n : Nat}
    (quorum : 2 * Pilot.total payload n < 3 * Pilot.signed raw payload n) :
    0 < Pilot.count raw n := by
  by_contra! empty
  have zero : Pilot.count raw n = 0 := by omega
  have none : (List.range n).filter (fun i => decide (Pilot.selected raw i)) = [] :=
    List.length_eq_zero_iff.mp ((mark_count raw n).trans zero)
  have signed : Pilot.signed raw payload n = 0 := by
    apply Finset.sum_eq_zero
    intro i hi
    have missing := (List.filter_eq_nil_iff.mp none) i (List.mem_range.mpr (Finset.mem_range.mp hi))
    simp only [decide_eq_true_eq] at missing
    simp [missing]
  omega

def markedSeats (statement : Bytes) : List Nat :=
  (List.range (Pilot.u16 statement 76)).filter (fun i => decide (Pilot.selected statement i))

theorem admitted_layout {statement payload rows hints tail : Bytes}
    (admitted : Read.parts statement payload = some (rows, hints, tail)) :
    expected statement rows hints = some (.ok (model rows hints (markedSeats statement) 0)) := by
  unfold Read.parts at admitted
  cases off : Read.offset statement payload with
  | none => simp [off] at admitted
  | some used =>
    simp only [off, Option.bind_some] at admitted
    obtain ⟨size, _, _, _, pos, cap, _, _, _, quorum, width, fits⟩ :=
      (Read.offset_iff statement payload used).mp off
    have usedPos : 0 < used := by omega
    have rowCount : rows.length = 88 * Pilot.u16 statement 76 := by
      have eq := congrArg (fun p : Option (Bytes × Bytes × Bytes) => p.map (fun x => x.1.length)) admitted
      simpa [partition, Nat.ne_of_gt usedPos, Nat.min_eq_left fits, Nat.min_eq_left (by omega : 88 * Pilot.u16 statement 76 ≤ used)] using eq.symm
    have hintCount : hints.length = 80 * Pilot.count statement (Pilot.u16 statement 76) := by
      have eq := congrArg (fun p : Option (Bytes × Bytes × Bytes) => p.map (fun x => x.2.1.length)) admitted
      simp [partition, Nat.ne_of_gt usedPos, Nat.min_eq_left fits] at eq
      omega
    have count : (markedSeats statement).length = Pilot.count statement (Pilot.u16 statement 76) :=
      mark_count _ _
    have rejected : reject (Pilot.u16 statement 76) rows.length hints.length (markedSeats statement).length = none :=
      (accepts _ _ _ _).mpr ⟨pos, cap, rowCount, by rw [count]; exact positive_count quorum, by rw [count, hintCount]⟩
    simp only [expected, size, ↓reduceIte, seats statement size]
    change some ((match reject _ _ _ (markedSeats statement).length with
      | none => .ok (model rows hints (markedSeats statement) 0)
      | some error => .error error) : Decoded) = _
    rw [rejected]

/-- Admission and path decoding agree on the required seats and lengths, and
    the reader receives precisely those slices returned by admission. -/
theorem from_admission (statement payload : Slice U8) :
    (do
      let parts ← RustRoster.admit statement payload
      match parts with
      | none => ok none
      | some (rows, hints, _) => read statement rows hints) ⦃ out =>
        out.map view = (Read.parts (bytes statement) (bytes payload)).map
          (fun (rows, hints, _) => .ok (model rows hints (markedSeats (bytes statement)) 0)) ⦄ := by
  apply spec_bind (Read.agrees statement payload)
  intro parts same
  cases parts with
  | none => simp [readParts] at same; simp [spec_ok, ← same]
  | some pair =>
    obtain ⟨rows, hints, tail⟩ := pair
    simp only [readParts] at same
    apply spec_mono (agrees statement rows hints)
    intro out checked
    rw [checked, ← same, Option.map_some]
    exact admitted_layout same.symm

end NamedRoster.PathInput
