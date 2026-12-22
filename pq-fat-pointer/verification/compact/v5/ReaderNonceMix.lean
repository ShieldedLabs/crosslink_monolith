module
public import RustNonce.Funs

/-! Relate the native four machine words to the portable XOF challenge. -/
@[expose] public section
namespace Compact.Portable.ReaderNonce
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol TapeBuffer RustNonce
set_option maxHeartbeats 480000

abbrev E := RustNonce.field.E
abbrev T := RustNonce.transcript.Transcript
abbrev S := RustNonce.transcript.Sponge

def limbs (x : E) : TapeDigest.Triple := (x.c0, x.c1, x.c2)
def scalar (x : E) : Scalar := TapeScalar.pack (TapeDigest.triple (limbs x))

theorem low_bound (p : Bytes) : low 8 p < 2^64 := by
  change RosterSpec.read p 0 8 < 2^64
  rw [PilotBridge.read_eight, Pilot.u64]
  have := u32_lt p 0
  have := u32_lt p (0+4)
  omega

theorem word_val (p : Bytes) : (RustNonce.word p).val = low 8 p := by
  rw [RustNonce.word, UScalar.ofNatCore_val_eq, Nat.mod_eq_of_lt (low_bound _)]

private theorem xor_pair (a b c d : Nat) (ha : a < 2^64) (hc : c < 2^64) :
    (a + 2^64 * b) ^^^ (c + 2^64 * d) = (a ^^^ c) + 2^64 * (b ^^^ d) := by
  have h := Nat.mod_add_div ((a + 2^64 * b) ^^^ (c + 2^64 * d)) (2^64)
  rw [Nat.xor_div_two_pow,Nat.xor_mod_two_pow,show (a + 2^64 * b) % 2^64 = a by omega,
      show (c + 2^64 * d) % 2^64 = c by omega,show (a + 2^64 * b) / 2^64 = b by omega,
      show (c + 2^64 * d) / 2^64 = d by omega] at h
  exact h.symm

private theorem pack_xor (a b c d : Nat) (ha : a < 2^64) (hb : b < 2^64) (hd : d < 2^64) :
    TapeScalar.pack (a ^^^ d,b ^^^ d,c) = TapeScalar.pack (a,b,c) ^^^ d ^^^ (d <<< 64) := by
  have h := xor_pair a (b+2^64*c) d d ha hd
  have k := xor_pair b c d 0 hb hd
  simp only [Nat.mul_zero, Nat.add_zero, Nat.xor_zero] at k
  have l : d ^^^ (d <<< 64) = d + 2^64 * d := by
    have j := xor_pair d 0 0 d hd (by decide)
    rw [Nat.shiftLeft_eq,Nat.mul_comm]
    simpa using j
  rw [Nat.xor_assoc,l,show TapeScalar.pack (a,b,c) = a + 2^64 * (b+2^64*c) by
        simp only [TapeScalar.pack]; omega,h,k]
  simp only [TapeScalar.pack]
  omega

def mixed (p : Bytes) : E :=
  let d := RustNonce.word (p.drop 24)
  ⟨RustNonce.word p ^^^ d, RustNonce.word (p.drop 8) ^^^ d, RustNonce.word (p.drop 16)⟩

theorem mixed_exact (p : Bytes) :
    (scalar (mixed p), (RustNonce.word (p.drop 24)).val) = mix p := by
  simp only [scalar, mixed, limbs, TapeDigest.triple, UScalar.val_xor, word_val, mix]
  rw [pack_xor _ _ _ _ (low_bound _) (low_bound _) (low_bound _),← TapeScalar.packed p]
  rfl
end Compact.Portable.ReaderNonce
