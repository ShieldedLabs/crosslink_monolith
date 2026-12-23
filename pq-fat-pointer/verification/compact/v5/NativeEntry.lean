module
import all TapeBufferReader
public import RustEntry.Funs
public import CompactCaller

/-!
The exported v5 standalone and expected-context verifiers pin the same
configuration. Length and caller checks reject independently of any result
from the equation pass. General agreement requires SecondLaw.
-/
@[expose] public section
namespace Compact.Portable.NativeEntry
open Aeneas Aeneas.Std Result WP RustPilot RustEntry FlatSpec FlatProtocol FlatContract
open RustEquations (SecondPass)
set_option maxHeartbeats 1100000

abbrev verify (s : SecondPass) := @v5.verify s
abbrev verifyFor (s : SecondPass) := @v5.verify_for s

theorem parameters : bytes v5.PARAMETERS.to_slice = [1,1,0,0] := by
  unfold v5.PARAMETERS
  rfl

theorem fixed : config 5#usize 1#usize v5.PARAMETERS.to_slice = FlatProtocol.cfg := by
  rw [config,parameters]
  rfl

theorem methods (s : SecondPass) :
    toRoster (@v5.Native.Insts.Rust_rosterKernelTape s) = NativeEquations.kernel s := rfl

theorem verify_eq (s : SecondPass) (st packet : Slice U8) :
    verify s st packet =
      RustRoster.verify (NativeEquations.kernel s) 5#usize 1#usize v5.PARAMETERS.to_slice st packet := by
  unfold verify v5.verify
  rw [lift,bind_ok]
  rfl

theorem verify_for_eq (s : SecondPass) (expected : Slice U8) (pin : Bool) (st packet : Slice U8) :
    verifyFor s expected pin st packet =
      RustRoster.verify_for (NativeEquations.kernel s) 5#usize 1#usize v5.PARAMETERS.to_slice
        expected pin st packet := by
  unfold verifyFor v5.verify_for
  rw [lift,bind_ok]
  rfl

theorem reject_lengths (s : SecondPass) (st packet : Slice U8)
    (bad : st.val.length ≠ 238 ∨ cap < packet.val.length ∨ packet.val.length < 12) :
    verify s st packet = ok false := by
  rw [verify_eq]
  exact lengths_reject _ _ _ _ _ _ bad

/-- Exact effect of the caller's expected bytes and signer-bitmap policy,
    for every possible implementation of the equation pass. -/
theorem gate (s : SecondPass) (expected : Slice U8) (pin : Bool) (st packet : Slice U8) :
    (CallerCheck.Pinned (bytes expected) pin (bytes st) →
      verifyFor s expected pin st packet = verify s st packet) ∧
    (¬CallerCheck.Pinned (bytes expected) pin (bytes st) →
      verifyFor s expected pin st packet = ok false) := by
  rw [verify_for_eq,verify_eq]
  unfold RustRoster.verify_for
  dsimp only
  rw [dimensions,bind_ok]
  split
  · obtain ⟨hit,check,pins⟩ := TapeBufferReader.found (CallerCheck.compare expected st pin)
    rw [check,bind_ok]
    exact ⟨fun good => ite_eq_left (pins.mpr good),fun bad => ite_eq_right (mt pins.mp bad)⟩
  · rename_i short
    unfold RustRoster.verify
    dsimp only
    rw [dimensions,bind_ok,ite_eq_right short]
    exact ⟨fun _ => rfl,fun _ => rfl⟩

theorem pinned (s : SecondPass) (expected : Slice U8) (pin : Bool) (st packet : Slice U8)
    (a b : Statement) (ha : bytes expected = a.encode) (hb : bytes st = b.encode) :
    ((CallerCheck.view a pin).Matches b →
      verifyFor s expected pin st packet = verify s st packet) ∧
    (¬(CallerCheck.view a pin).Matches b →
      verifyFor s expected pin st packet = ok false) := by
  have h := gate s expected pin st packet
  rw [ha,hb,CallerCheck.fields_iff] at h
  exact h

theorem contextual_iff (s : SecondPass) (expected : Slice U8) (pin : Bool) (st packet : Slice U8) :
    verifyFor s expected pin st packet = ok true ↔
      CallerCheck.Pinned (bytes expected) pin (bytes st) ∧ verify s st packet = ok true := by
  obtain ⟨good,bad⟩ := gate s expected pin st packet
  by_cases h : CallerCheck.Pinned (bytes expected) pin (bytes st)
  · rw [good h,and_iff_right h]
  · rw [bad h]
    simp only [Result.ok.injEq,Bool.false_eq_true,h,false_and]

theorem reject_for_lengths (s : SecondPass) (expected : Slice U8) (pin : Bool)
    (st packet : Slice U8) (bad : expected.val.length ≠ 238 ∨ st.val.length ≠ 238 ∨
      cap < packet.val.length ∨ packet.val.length < 12) :
    verifyFor s expected pin st packet = ok false := by
  obtain ⟨good,reject⟩ := gate s expected pin st packet
  by_cases h : CallerCheck.Pinned (bytes expected) pin (bytes st)
  · rw [good h]
    apply reject_lengths
    exact bad.resolve_left (not_not.mpr (by simpa only [bytes_length] using h.1))
  · exact reject h

theorem standalone (s : SecondPass) (law : NativeEquations.SecondLaw s) (st packet : Slice U8) :
    verify s st packet ⦃ result =>
      result = Compact.verify FlatProtocol.cfg ⟨bytes st,bytes packet⟩ ⦄ := by
  rw [verify_eq]
  exact fixed ▸ driver (NativeEquations.laws s law) 5#usize 1#usize v5.PARAMETERS.to_slice st packet

theorem accepts (s : SecondPass) (law : NativeEquations.SecondLaw s) (st packet : Slice U8) :
    verify s st packet ⦃ result =>
      result = true ↔ Accepts candidate FlatProtocol.cfg ⟨bytes st,bytes packet⟩ ⦄ := by
  apply spec_mono (standalone s law st packet)
  intro result he
  rw [he,verify_iff Honest.emit]
  rfl

theorem delivered (s : SecondPass) (law : NativeEquations.SecondLaw s)
    (expected : Slice U8) (pin : Bool) (st packet : Slice U8) :
    verifyFor s expected pin st packet ⦃ result =>
      result = true ↔ CallerCheck.Intended (bytes expected) pin FlatProtocol.cfg
        ⟨bytes st,bytes packet⟩ ⦄ := by
  rw [verify_for_eq]
  exact fixed ▸ CallerCheck.verify_for (NativeEquations.laws s law)
    5#usize 1#usize v5.PARAMETERS.to_slice expected pin st packet

end Compact.Portable.NativeEntry
