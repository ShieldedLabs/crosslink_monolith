module
public import RustYmm.Types
public import RustWide.FunsExternal
public import RustField.Equations
@[expose] public section
open Aeneas Aeneas.Std Result
open core.core_arch.x86
noncomputable section
set_option linter.internalConstructors false
set_option linter.style.nameCheck false

namespace RustYmm

def words (a : __m256i) : Std.Array U64 4#usize :=
  Std.Array.make 4#usize [a.w0,a.w1,a.w2,a.w3]

/- These are the only size queries and transmute_copy instance in this extraction. -/
open Classical in
def core.mem.size_of (T : Type) : Result Std.Usize :=
  if T = __m256i ∨ T = Std.Array U64 4#usize then ok 32#usize else fail .panic

open Classical in
def core.mem.transmute_copy {Src : Type} (Dst : Type) (v : Src) : Result Dst :=
  if h : Src = __m256i then
    if k : Std.Array U64 4#usize = Dst then ok (cast k (words (cast h v)))
    else fail .panic
  else fail .panic

/-- Single read-only byte-slice load at offset zero. Use the byte list
directly as the input of the byte-shuffle instruction. -/
def core.slice.Slice.as_ptr (s : Slice U8) : Result (List U8) := ok s.val
def core.ptr.const_ptr.RawPtrConstT.cast (_ty : Type) (bytes : List U8) :
    Result (List U8) := ok bytes

def byte (t : List U8) (offset : Nat) (c : U64) : U64 :=
  ⟨((t[offset + c.val]?.getD 0#u8).bv.setWidth 64)⟩

/-- Width-restricted byte-shuffle. At indices below 16 all upper seven
control bytes select table entry zero. The guard ensures it equals zero. -/
def shuffle (t : List U8) (c : __m256i) : Result __m256i :=
  if t[0]? = some 0#u8 ∧ t[16]? = some 0#u8 ∧
    c.w0.val < 16 ∧ c.w1.val < 16 ∧ c.w2.val < 16 ∧ c.w3.val < 16 then
    ok ⟨byte t 0 c.w0,byte t 0 c.w1,byte t 16 c.w2,byte t 16 c.w3⟩
  else fail .panic

def prod (a b : U64) : U128 := ⟨BitVec.ofNat 128 (ScalarBridge.cl a.val b.val 64)⟩

def pack (a b : U128) : __m256i :=
  ⟨⟨a.bv.setWidth 64⟩, ⟨(a.bv >>> 64).setWidth 64⟩, ⟨b.bv.setWidth 64⟩,
   ⟨(b.bv >>> 64).setWidth 64⟩⟩

end RustYmm
namespace core.core_arch.x86
open RustYmm

def __m256i.Insts.CoreCloneClone.clone (x : __m256i) : Result __m256i := ok x
def avx._mm256_loadu_si256 (bs : List U8) : Result (List U8) :=
  if bs.length = 32 then ok bs else fail .panic
def avx._mm256_set_epi64x (d c b a : I64) : Result __m256i :=
  ok ⟨⟨a.bv⟩,⟨b.bv⟩,⟨c.bv⟩,⟨d.bv⟩⟩
def avx2._mm256_shuffle_epi8 := shuffle
def avx2._mm256_unpacklo_epi64 (a b : __m256i) : Result __m256i :=
  ok ⟨a.w0,b.w0,a.w2,b.w2⟩
def avx2._mm256_unpackhi_epi64 (a b : __m256i) : Result __m256i :=
  ok ⟨a.w1,b.w1,a.w3,b.w3⟩
def avx2._mm256_slli_epi64 (n : I32) (a : __m256i) : Result __m256i :=
  ok ⟨⟨a.w0.bv <<< n.bv.toNat⟩,⟨a.w1.bv <<< n.bv.toNat⟩,
      ⟨a.w2.bv <<< n.bv.toNat⟩,⟨a.w3.bv <<< n.bv.toNat⟩⟩
def avx2._mm256_srli_epi64 (n : I32) (a : __m256i) : Result __m256i :=
  ok ⟨⟨a.w0.bv >>> n.bv.toNat⟩,⟨a.w1.bv >>> n.bv.toNat⟩,
      ⟨a.w2.bv >>> n.bv.toNat⟩,⟨a.w3.bv >>> n.bv.toNat⟩⟩
def avx2._mm256_xor_si256 (a b : __m256i) : Result __m256i :=
  ok ⟨a.w0 ^^^ b.w0,a.w1 ^^^ b.w1,a.w2 ^^^ b.w2,a.w3 ^^^ b.w3⟩
def vpclmulqdq._mm256_clmulepi64_epi128 (n : I32) (a b : __m256i) : Result __m256i :=
  let s := n.bv.getLsbD 0
  let t := n.bv.getLsbD 4
  ok (pack (prod (if s then a.w1 else a.w0) (if t then b.w1 else b.w0))
           (prod (if s then a.w3 else a.w2) (if t then b.w3 else b.w2)))
end core.core_arch.x86
