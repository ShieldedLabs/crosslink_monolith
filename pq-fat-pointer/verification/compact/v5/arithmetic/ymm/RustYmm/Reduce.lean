module
public import RustYmm.Table
@[expose] public section
namespace RustYmm
open Aeneas Aeneas.Std Result ScalarBridge
open _root_.core.core_arch.x86
open field.gf2_64x3 field.gf2_64x3.x86_64
set_option linter.internalConstructors false
noncomputable section

def nibble (x : U64) : U64 := ⟨x.bv >>> 60⟩

def low (x : BitVec 64) : BitVec 64 := x ^^^ (x <<< 1) ^^^ (x <<< 3) ^^^ (x <<< 4)

def spill (x : BitVec 64) : BitVec 64 := (x >>> 63) ^^^ (x >>> 61) ^^^ (x >>> 60)

theorem nibble_bound (x : U64) : (nibble x).val < 16 := by
  change (x.bv >>> 60).toNat < 16
  rw [BitVec.toNat_ushiftRight, Nat.shiftRight_eq_div_pow]
  have h : x.bv.toNat < 2^64 := x.bv.isLt
  omega

theorem byte_eq (x : U64) (j : Nat) (hj : j = 0 ∨ j = 16) :
    byte table j (nibble x) = (⟨low (spill x.bv)⟩ : U64) := by
  have h := nibble_bound x
  have finite : ∀ i : Fin 16, ∀ o : Fin 2,
      byte table (16*o.val) ⟨BitVec.ofNat 64 i.val⟩ =
       (let y := BitVec.ofNat 64 i.val
        (⟨low ((y >>> 3) ^^^ (y >>> 1) ^^^ y)⟩ : U64)) := by decide +kernel
  obtain ⟨o,rfl⟩ : ∃ o : Fin 2, j = 16*o.val := by
    rcases hj with rfl | rfl
    · exact ⟨0,rfl⟩
    · exact ⟨1,rfl⟩
  have q := finite ⟨(nibble x).val,h⟩ o
  have val : BitVec.ofNat 64 (nibble x).val = x.bv >>> 60 := by
    change BitVec.ofNat 64 (x.bv >>> 60).toNat = _
    simp
  simp only [val, ← BitVec.shiftRight_add] at q
  exact q

theorem shuffle_eq (a : __m256i) :
    avx2._mm256_shuffle_epi8 table ⟨nibble a.w0,nibble a.w1,nibble a.w2,nibble a.w3⟩ =
    ok ⟨⟨low (spill a.w0.bv)⟩,⟨low (spill a.w1.bv)⟩,⟨low (spill a.w2.bv)⟩,⟨low (spill a.w3.bv)⟩⟩ := by
  have h0 : table[0]? = some 0#u8 := by decide +kernel
  have h16 : table[16]? = some 0#u8 := by decide +kernel
  simp only [avx2._mm256_shuffle_epi8, shuffle, h0, h16, nibble_bound, and_self,
    ite_true, byte_eq _ 0 (by decide), byte_eq _ 16 (by decide)]

def red (l h : U64) : U64 :=
  ⟨l.bv ^^^ low (h.bv ^^^ spill h.bv)⟩

theorem red_eq (l h : U64) :
    ((l ^^^ (h ^^^ (⟨h.bv <<< 1⟩ : U64))) ^^^ ((⟨low (spill h.bv)⟩ : U64) ^^^
      (⟨(h.bv ^^^ (h.bv <<< 1)) <<< 3⟩ : U64))) = red l h := by
  apply UScalar.eq_of_val_eq
  apply congrArg BitVec.toNat
  have mk (x : BitVec 64) : (⟨x⟩ : U64).bv = x := rfl
  simp only [red, low, UScalar.bv_xor, mk, BitVec.shiftLeft_xor_distrib, ← BitVec.shiftLeft_add]
  norm_num
  ac_rfl

theorem reduce_lanes (l h : __m256i) : reduce_lanes256 l h =
    ok ⟨red l.w0 h.w0,red l.w1 h.w1,red l.w2 h.w2,red l.w3 h.w3⟩ := by
  have tab : (Std.Array.to_slice (state 32)).val = table := by
    change (state 32).val = table
    rw [state_val]
    simp [List.take_of_length_le (by simp [table] : table.length ≤ 32)]
  have load : avx._mm256_loadu_si256 table = ok table :=
    by simp [avx._mm256_loadu_si256, table]
  have shift (x : __m256i) : avx2._mm256_srli_epi64 60#i32 x =
      ok ⟨nibble x.w0,nibble x.w1,nibble x.w2,nibble x.w3⟩ := rfl
  simp only [reduce_lanes256, table_eq, lift, bind_ok, core.slice.Slice.as_ptr,
    core.ptr.const_ptr.RawPtrConstT.cast, tab, load, shift, shuffle_eq,
    avx2._mm256_slli_epi64, avx2._mm256_xor_si256, UScalar.bv_xor,
    show (1#i32 : I32).bv.toNat = 1 by rfl, show (3#i32 : I32).bv.toNat = 3 by rfl]
  apply congrArg Result.ok
  rw [__m256i.mk.injEq]
  exact ⟨red_eq _ _,red_eq _ _,red_eq _ _,red_eq _ _⟩

theorem reduce_words (x : U128) :
    red ⟨x.bv.setWidth 64⟩ ⟨(x.bv >>> 64).setWidth 64⟩ = RustField.reduced x := by
  apply UScalar.eq_of_val_eq
  apply congrArg BitVec.toNat
  change (x.bv.setWidth 64 ^^^ low (((x.bv >>> 64).setWidth 64) ^^^
    spill ((x.bv >>> 64).setWidth 64))) = RustField.reduceBits x.bv
  simp only [low, spill, RustField.reduceBits, BitVec.xor_assoc]
end
end RustYmm
