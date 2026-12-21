module
public import CompactLengths

/-!
APP-11. The node supplies a trusted encoding of vote, roster length and
roster root. The bitmap is compared only when bound by the block. In both
modes the full submitted statement is passed unmodified to the verifier.
-/

@[expose] public section
namespace Compact.Portable.CallerCheck
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatContract FlatProtocol

set_option maxHeartbeats 1500000

def Same (a b : Bytes) (i stop : Nat) : Prop :=
  (a.drop i).take (stop - i) = (b.drop i).take (stop - i)

theorem matchRange (a b : Slice U8) (i stop : Usize)
    (ha : stop.val ≤ a.val.length) (hb : stop.val ≤ b.val.length) :
    RustRoster.match_range_loop a b i stop ⦃ yes =>
      yes = true ↔ Same (bytes a) (bytes b) i.val stop.val ⦄ := by
  unfold RustRoster.match_range_loop
  split
  · have lo : i.val < stop.val := by scalar_tac
    step as ⟨x, hx⟩
    step as ⟨y, hy⟩
    have head : Same (bytes a) (bytes b) i.val stop.val ↔
        x = y ∧ Same (bytes a) (bytes b) (i.val + 1) stop.val := by
      have ia : i.val < a.val.length := by omega
      have ib : i.val < b.val.length := by omega
      have e : UInt8.ofBitVec a.val[i.val].bv = UInt8.ofBitVec b.val[i.val].bv ↔ x = y := by
        rw [hx, hy]
        exact ⟨fun h => UScalar.eq_of_val_eq (congrArg UInt8.toNat h), by
          intro same
          rw [same]⟩
      unfold Same bytes
      rw [← List.map_drop, ← List.map_drop, List.drop_eq_getElem_cons ia, List.drop_eq_getElem_cons ib,
        show stop.val - i.val = stop.val - (i.val + 1) + 1 by omega]
      simp only [List.map_cons, List.take_succ_cons, List.cons.injEq, e, ← List.map_drop]
    rw [head]
    split
    · rename_i ne
      simp [spec_ok, bne_iff_ne.mp ne]
    · rename_i eq
      have same : x = y := UScalar.eq_of_val_eq (by simpa using eq)
      step as ⟨next, hnext⟩
      apply spec_mono (matchRange a b next stop ha hb)
      intro yes ih
      simpa only [same, true_and, hnext] using ih
  · have done : stop.val ≤ i.val := by scalar_tac
    simp [spec_ok, Same, Nat.sub_eq_zero_of_le done]
termination_by stop.val - i.val
decreasing_by scalar_decr_tac

def Pinned (expected : Bytes) (pin : Bool) (st : Bytes) : Prop :=
  expected.length = 238 ∧ st.length = 238 ∧
    if pin then expected = st else
    expected.take 78 = st.take 78 ∧ expected.drop 206 = st.drop 206

theorem compare (a b : Slice U8) (pin : Bool) :
    RustRoster.matches_expected a pin b ⦃ yes =>
      yes = true ↔ Pinned (bytes a) pin (bytes b) ⦄ := by
  unfold RustRoster.matches_expected
  dsimp only
  split
  · have bad : a.val.length ≠ 238 := by scalar_tac
    simp [Pinned, spec_ok, bad]
  have ha : a.val.length = 238 := by scalar_tac
  split
  · have bad : b.val.length ≠ 238 := by scalar_tac
    simp [Pinned, spec_ok, bad]
  have hb : b.val.length = 238 := by scalar_tac
  have e (x : Slice U8) (n : x.val.length = 238) :
      (bytes x).take 238 = bytes x := List.take_of_length_le (by simp [n])
  have d (x : Slice U8) (n : x.val.length = 238) :
      ((bytes x).drop 206).take 32 = (bytes x).drop 206 :=
    List.take_of_length_le (by simp [n])
  unfold RustRoster.match_range
  split
  · rename_i locked
    apply spec_mono (matchRange a b 0#usize 238#usize (by simp [ha]) (by simp [hb]))
    intro yes h
    simpa [Same, Pinned, ha, hb, locked, e a ha, e b hb] using h
  · rename_i free
    apply spec_bind (matchRange a b 0#usize 78#usize (by simp [ha]) (by simp [hb]))
    intro first h
    have firstIff : first = true ↔ (bytes a).take 78 = (bytes b).take 78 := by
      simpa [Same] using h
    split
    · rename_i hit
      apply spec_mono (matchRange a b 206#usize 238#usize (by simp [ha]) (by simp [hb]))
      intro yes tailEq
      simpa [Same, Pinned, ha, hb, free, firstIff.mp hit, d a ha, d b hb] using tailEq
    · rename_i miss
      simp [spec_ok, Pinned, ha, hb, free, mt firstIff.mpr miss]

def view (a : Statement) (pin : Bool) : Caller :=
  if pin then Caller.fixed a else Caller.submitted a

def headerFields := fields voteWire (unsigned 2)

theorem firstFields (s : Statement) :
    s.encode.take 78 = (headerFields (s.vote, s.seats)).val := by
  rw [statement_bytes, ← List.append_assoc]
  have size : ((voteWire s.vote).val ++ littleEndian 2 s.seats.val).length = 78 :=
    by simp [(voteWire s.vote).property]
  exact size ▸ List.take_left

/-- The 110 always-pinned bytes are exactly the vote, roster length and
    commitment. A committed bitmap additionally fixes all 128 signer bytes. -/
theorem fields_iff (a s : Statement) (pin : Bool) :
    Pinned a.encode pin s.encode ↔ (view a pin).Matches s := by
  cases pin
  · simp only [Pinned, Statement.encode_length, true_and, Bool.false_eq_true, ↓reduceIte,
      firstFields, root_field, view, Caller.submitted_iff, ← Subtype.ext_iff,
      headerFields.injective.eq_iff, Prod.mk.injEq]
    exact ⟨fun h => ⟨h.1.1.symm, h.1.2.symm, h.2.symm⟩,
      fun h => ⟨⟨h.1.symm, h.2.1.symm⟩, h.2.2.symm⟩⟩
  · simp [Pinned, view, Caller.fixed_iff, Statement.encode_injective.eq_iff, eq_comm]

def Intended (a : Bytes) (pin : Bool) (c : Config) (r : Request) : Prop :=
  ∃ expected : Statement, a = expected.encode ∧
    FlatProtocol.Delivered (view expected pin) c r

theorem intended_iff (a : Bytes) (pin : Bool) (c : Config) (r : Request) :
    Intended a pin c r ↔ Pinned a pin r.statement ∧ Accepts candidate c r := by
  constructor
  · rintro ⟨expected, rfl, ⟨s, read⟩, ok⟩
    obtain ⟨wire, checked, _⟩ := ((view expected pin).accepted_iff s r).mp ⟨read, ok⟩
    exact ⟨wire.symm ▸ (fields_iff expected s pin).mpr checked, ok⟩
  · rintro ⟨pins, ok⟩
    let e := statementWire.symm ⟨a, pins.1⟩
    have encoded : a = e.encode := (decode_iff a e).mp (by
      unfold decodeStatement
      rw [dite_eq_left pins.1])
    obtain ⟨s, ⟨wire, _⟩, _⟩ := accepts_header _ _ ok
    rw [encoded, wire] at pins
    have out := ((view e pin).accepted_iff s r).mpr ⟨wire, (fields_iff e s pin).mp pins, ok⟩
    exact ⟨e, encoded, ⟨s, out.1⟩, ok⟩

variable {K T : Type} {k : RustRoster.Kernel K T} {rel : T → List Event → Prop}

/-- The translated node entry point is total and agrees with the intended
    delivery relation, including malformed expected contexts and proofs. -/
theorem verify_for (laws : Laws k rel) (v f : Usize) (params a : Slice U8)
    (pin : Bool) (st proof : Slice U8) :
    RustRoster.verify_for k v f params a pin st proof ⦃ yes =>
      yes = true ↔ Intended (bytes a) pin (config v f params) ⟨bytes st, bytes proof⟩ ⦄ := by
  unfold RustRoster.verify_for
  dsimp only
  rw [dimensions]
  simp only [Slice.len_val, Slice.length, bind_ok, intended_iff, candidate, ← verify_iff Honest.emit]
  split
  · apply spec_bind (compare a st pin)
    intro hit pins
    split
    · rename_i got
      apply spec_mono (driver laws v f params st proof)
      intro b h
      rw [h, and_iff_right (pins.mp got)]
    · rename_i failed
      simp [spec_ok, mt pins.mpr failed]
  · rename_i bad
    simp [spec_ok, verify, bad]

theorem mixed (v f : Usize) (params a : Slice U8) (pin : Bool) (st proof : Slice U8) :
    RustRoster.verify_for leanKernel v f params a pin st proof ⦃ yes =>
      yes = true ↔ Intended (bytes a) pin (config v f params) ⟨bytes st, bytes proof⟩ ⦄ :=
  verify_for lean_laws v f params a pin st proof

end Compact.Portable.CallerCheck
