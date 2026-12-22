module
public import PositionBits
public import RustGeometry
public import TapeDigest

/-!
Correspondence of the complete extracted Rust position decoder, including
its guards, with the little-endian field at the query site. Each input is
three machine words. The byte interface below uses the existing scalar codec.
-/
@[expose] public section
namespace Compact.Portable.ReaderPositions
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP
open FlatSpec FlatProtocol
set_option maxHeartbeats 1050000

/-- A two-limb window has enough room for all 64 result bits even when
    the low offset is 63. Every intermediate u128 operation is in range. -/
theorem window (a b : U64) (s d : Usize) (start : s.val < 64) (width : d.val ≤ 64) :
    RustGeometry.window a b s d ⦃ out =>
      out.val = ((a.val + 2^64*b.val) >>> s.val) % 2^d.val ⦄ := by
  unfold RustGeometry.window
  simp only [lift,bind_ok]
  have ha : a.val < 2^64 := a.hBounds
  have hb : b.val < 2^64 := b.hBounds
  have bound : 2^d.val ≤ 2^64 := Nat.pow_le_pow_right (by decide) width
  have one := Nat.two_pow_pos d.val
  apply spec_bind (U128.ShiftLeft_IScalar_spec (UScalar.cast .U128 b)
    64#i32 (by scalar_tac) (by scalar_tac))
  intro hi hh
  have upper : hi.val = 2^64*b.val := by
    rw [hh.1,U64.cast_U128_val_eq,Nat.shiftLeft_eq]
    change b.val * 2^64 % U128.size = _
    rw [U128.size,U128.numBits,UScalarTy.U128_numBits_eq,Nat.mod_eq_of_lt (by omega),Nat.mul_comm]
  apply spec_bind (U128.add_spec (x := UScalar.cast .U128 a) (y := hi)
    (by rw [U64.cast_U128_val_eq,upper,U128.max_eq]; omega))
  intro pair hp
  apply spec_bind (U128.ShiftRight_spec pair s (by omega))
  intro bits moved
  apply spec_bind (U128.ShiftLeft_spec 1#u128 d (by omega))
  intro top ht
  have power : top.val = 2^d.val := by
    rw [ht.1,Nat.shiftLeft_eq]
    change 1 * 2^d.val % U128.size = _
    rw [Nat.one_mul,U128.size,U128.numBits,UScalarTy.U128_numBits_eq,Nat.mod_eq_of_lt (by omega)]
  apply spec_bind (U128.sub_spec (x := top) (y := 1#u128)
    (by change 1 ≤ _; omega))
  intro mask hm
  have exactMask : mask.val = 2^d.val - 1 := by rw [hm.1,power]; rfl
  have small := Nat.lt_of_lt_of_le (Nat.mod_lt bits.val one) bound
  rw [spec_ok,UScalar.cast_val_eq,UScalar.val_and,exactMask,Nat.and_two_pow_sub_one_eq_mod,
    UScalarTy.U64_numBits_eq,Nat.mod_eq_of_lt small,moved.1,hp,U64.cast_U128_val_eq,upper]

def expected (x depth j : Nat) : Option Nat :=
  if 0 < depth ∧ depth ≤ 64 ∧ j < 192/depth then some (PositionBits.field x depth j) else none

theorem position (x : TapeDigest.Triple) (d j : Usize) :
    RustGeometry.position x d j ⦃ out => out.map UScalar.val =
      expected (TapeScalar.pack (TapeDigest.triple x)) d.val j.val ⦄ := by
  unfold RustGeometry.position
  split
  · have h : ¬ 0 < d.val := by scalar_tac
    simp [expected,h]
  split
  · have h : ¬ d.val ≤ 64 := by scalar_tac
    simp [expected,h]
  have pos : 0 < d.val := by scalar_tac
  have width : d.val ≤ 64 := by scalar_tac
  step as ⟨batch,hb⟩
  split
  · have h : ¬ j.val < 192/d.val := by scalar_tac
    simp [expected,h]
  have full : j.val < 192/d.val := by scalar_tac
  have endAt := PositionBits.fits pos full
  rw [expected,ite_eq_left ⟨pos,width,full⟩,PositionBits.field]
  apply spec_bind (Usize.mul_spec (x := j) (y := d) (by scalar_tac))
  intro offset hoff
  obtain ⟨a,b,c⟩ := x
  change offset.val = j.val*d.val at hoff
  rw [← hoff]
  have ha : a.val < 2^64 := a.hBounds
  have hb' : b.val < 2^64 := b.hBounds
  split
  · have start : offset.val < 64 := by scalar_tac
    apply spec_bind (window a b offset d start width)
    intro q hq
    rw [spec_ok,Option.map_some,hq,PositionBits.first _ _ c.val _ _ ha hb' width start]
    rfl
  have later : 64 ≤ offset.val := by scalar_tac
  split
  · have mid : offset.val < 128 := by scalar_tac
    step as ⟨s,hs⟩
    apply spec_bind (window b c s d (by omega) width)
    intro q hq
    rw [spec_ok,Option.map_some,hq,hs,PositionBits.second a.val _ _ _ _ ha later]
    rfl
  have last : 128 ≤ offset.val := by scalar_tac
  step as ⟨s,hs⟩
  apply spec_bind (window c 0#u64 s d (by omega) width)
  intro q hq
  rw [spec_ok,Option.map_some,hq,hs]
  change some ((c.val + 2^64*0) >>> (offset.val-128) % 2^d.val) = _
  rw [Nat.mul_zero,Nat.add_zero,PositionBits.third a.val b.val _ _ _ ha hb' last]
  rfl

/-- Split even an unbounded natural challenge into its low three limbs.
    No bound on a caller's cached challenge is needed. -/
def limbs (x : Nat) : TapeDigest.Triple :=
  (⟨BitVec.ofNat 64 x⟩,⟨BitVec.ofNat 64 (x / 2^64)⟩,⟨BitVec.ofNat 64 (x / 2^128)⟩)

theorem challenge (x : Nat) (d j : Usize) (pos : 0 < d.val)
    (width : d.val ≤ 64) (full : j.val < 192/d.val) :
    RustGeometry.position (limbs x) d j ⦃ out => out.map UScalar.val =
      some (PositionBits.field x d.val j.val) ⦄ := by
  apply spec_mono (position (limbs x) d j)
  intro out h
  rw [h,expected,ite_eq_left ⟨pos,width,full⟩]
  simp only [limbs,TapeScalar.pack,TapeDigest.triple,UScalar.val]
  exact congrArg some (PositionBits.split_low x _ _ pos full)

/-- Composition check on the transported scalar. The production position
    helper consumes limbs directly, without re-reading transcript bytes. -/
def decode (p : Slice U8) (d j : Usize) : Result (Option U64 × Slice U8) := do
  let (words,tail) ← RustRoster.tape_scalar p
  match words with
  | none => ok (none,tail)
  | some x =>
    let q ← RustGeometry.position x d j
    ok (q,tail)

open RustPilot in
theorem bytes_exact (p : Slice U8) (d j : Usize) :
    decode p d j ⦃ out =>
      if 24 ≤ (bytes p).length then
        out.1.map UScalar.val = expected (low 24 (bytes p)) d.val j.val ∧
          bytes out.2 = (bytes p).drop 24
      else out.1 = none ∧ bytes out.2 = (bytes p).drop (TapeScalar.shortUsed (bytes p).length) ⦄ := by
  unfold decode
  apply spec_bind (TapeScalar.exact_read p)
  rintro ⟨o,tail⟩ h
  by_cases ready : 24 ≤ (bytes p).length
  · simp only [ready,ite_true,TapeScalar.decode,Prod.mk.injEq] at h ⊢
    rcases o with _ | x
    · simp at h
    have same : TapeDigest.triple x = TapeScalar.limbs (bytes p) := Option.some.inj h.1.1
    apply spec_bind (position x d j)
    intro q hq
    rw [same,h.2] at hq
    exact (spec_ok _).mpr ⟨hq,h.1.2⟩
  · simp only [ready,ite_false,TapeScalar.decode,Prod.mk.injEq] at h ⊢
    rcases o with _ | x
    · exact (spec_ok _).mpr ⟨rfl,h.2⟩
    · simp at h

end Compact.Portable.ReaderPositions
