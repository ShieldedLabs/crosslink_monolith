module
public import RustField.Funs
@[expose] public section
open Aeneas Aeneas.Std Result
namespace RustField

def reduceBits (p : BitVec 128) : BitVec 64 :=
  let lo := p.setWidth 64
  let hi := (p >>> 64).setWidth 64
  let spill := (hi >>> 63) ^^^ (hi >>> 61) ^^^ (hi >>> 60)
  let v := hi ^^^ spill
  lo ^^^ v ^^^ (v <<< 1) ^^^ (v <<< 3) ^^^ (v <<< 4)

def reduced (p : U128) : U64 := ⟨reduceBits p.bv⟩
private theorem shl1 (a : U64) : a <<< 1#i32 = ok (⟨a.bv <<< 1⟩ : U64) := by rfl
private theorem shl2 (a : U64) : a <<< 2#i32 = ok (⟨a.bv <<< 2⟩ : U64) := by rfl
private theorem shl3 (a : U64) : a <<< 3#i32 = ok (⟨a.bv <<< 3⟩ : U64) := by rfl
private theorem shl4 (a : U64) : a <<< 4#i32 = ok (⟨a.bv <<< 4⟩ : U64) := by rfl
private theorem shr1 (a : U64) : a >>> 1#i32 = ok (⟨a.bv >>> 1⟩ : U64) := by rfl
private theorem shr60 (a : U64) : a >>> 60#i32 = ok (⟨a.bv >>> 60⟩ : U64) := by rfl
private theorem shr61 (a : U64) : a >>> 61#i32 = ok (⟨a.bv >>> 61⟩ : U64) := by rfl
private theorem shr63 (a : U64) : a >>> 63#i32 = ok (⟨a.bv >>> 63⟩ : U64) := by rfl
private theorem shrHi (a : U128) :
    a >>> 64#i32 = ok (⟨a.bv >>> 64⟩ : U128) := by rfl
private theorem shlHi (a : U128) :
    a <<< 64#i32 = ok (⟨a.bv <<< 64⟩ : U128) := by rfl

theorem reduce_ok (p : U128) : field.reduce p = ok (reduced p) := by
  simp only [field.reduce, lift, bind_ok, shrHi,
    shr63, shr61,
    shr60, shl1,
    shl3, shl4]
  rfl

set_option maxHeartbeats 1600000 in
theorem reduce_xor (x y : BitVec 128) :
    reduceBits (x ^^^ y) = (reduceBits x ^^^ reduceBits y) := by
  unfold reduceBits
  simp only [BitVec.setWidth_xor, BitVec.shiftLeft_xor_distrib, BitVec.ushiftRight_xor_distrib]
  ac_rfl

theorem reduced_xor (x y : U128) :
    reduced (x ^^^ y) = (reduced x ^^^ reduced y) := by
  exact congrArg (fun a => UScalar.mk (ty := .U64) a) (reduce_xor x.bv y.bv)


set_option maxHeartbeats 900000 in
theorem low_total (a b : U64) : ∃ q, field.clmul_low a b = ok q := by
  simp only [field.clmul_low, lift, bind_ok, field.clmul_low.M1, field.clmul_low.M2,
    field.clmul_low.M3, shl1, shl2,
    shl3]
  exact ⟨_, rfl⟩

theorem product_total (a b : U64) : ∃ q, field.clmul a b = ok q := by
  obtain ⟨lo, hlo⟩ := low_total a b
  obtain ⟨hi, hhi⟩ := low_total ⟨a.bv.reverse⟩ ⟨b.bv.reverse⟩
  simp only [field.clmul, core.num.U64.reverse_bits, hlo, hhi, lift, bind_ok, shlHi,
    shr1]
  exact ⟨_, rfl⟩

noncomputable def product (a b : U64) : U128 := Classical.choose (product_total a b)

theorem product_ok (a b : U64) : field.clmul a b = ok (product a b) :=
  Classical.choose_spec (product_total a b)

end RustField
