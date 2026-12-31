module
public import RustXmm.Types
public import RustYmm.Bridge
@[expose] public section
open Aeneas Aeneas.Std Result
namespace RustXmm
open _root_.RustXmm.core.core_arch.x86
set_option linter.style.nameCheck false
noncomputable section
abbrev W := Std.Array U64 2#usize
def pair64 (x y : U64) : W := Std.Array.make 2#usize [x,y]
def reg (a : W) : U64 × U64 := (a.val[0]?.getD 0#u64,a.val[1]?.getD 0#u64)

open Classical in
def core.mem.size_of (T : Type) : Result Std.Usize :=
  if T = W then ok 16#usize else fail .panic

open Classical in
def core.mem.transmute_copy {Src : Type} (Dst : Type) (v : Src) : Result Dst :=
  if h : Src = Dst then ok (cast h v) else fail .panic

def core.slice.Slice.as_ptr (s : Slice U8) : Result (List U8) := ok s.val
def core.ptr.const_ptr.RawPtrConstT.cast (_ty : Type) (bytes : List U8) :
    Result (List U8) := ok bytes

def pack (x : U128) : __m128i := pair64 ⟨x.bv.setWidth 64⟩ ⟨(x.bv >>> 64).setWidth 64⟩

namespace core.core_arch.x86
def __m128i.Insts.CoreCloneClone.clone (x : __m128i) : Result __m128i := ok x
def sse2._mm_loadu_si128 (bs : List U8) : Result (List U8) :=
  if 16 ≤ bs.length then ok (bs.take 16) else fail .panic
def ssse3._mm_shuffle_epi8 (t : List U8) (c : __m128i) : Result __m128i :=
  if t[0]? = some 0#u8 ∧ (reg c).1.val < 16 ∧ (reg c).2.val < 16 then
    ok (pair64 (RustYmm.byte t 0 (reg c).1) (RustYmm.byte t 0 (reg c).2))
  else fail .panic
def sse2._mm_unpacklo_epi64 (a b : __m128i) : Result __m128i := ok (pair64 (reg a).1 (reg b).1)
def sse2._mm_unpackhi_epi64 (a b : __m128i) : Result __m128i := ok (pair64 (reg a).2 (reg b).2)
def sse2._mm_slli_epi64 (n : I32) (a : __m128i) : Result __m128i :=
  ok (pair64 ⟨(reg a).1.bv <<< n.bv.toNat⟩ ⟨(reg a).2.bv <<< n.bv.toNat⟩)
def sse2._mm_srli_epi64 (n : I32) (a : __m128i) : Result __m128i :=
  ok (pair64 ⟨(reg a).1.bv >>> n.bv.toNat⟩ ⟨(reg a).2.bv >>> n.bv.toNat⟩)
def sse2._mm_xor_si128 (a b : __m128i) : Result __m128i := ok (pair64 ((reg a).1 ^^^ (reg b).1) ((reg a).2 ^^^ (reg b).2))
def pclmulqdq._mm_clmulepi64_si128 (n : I32) (a b : __m128i) : Result __m128i :=
  let s := n.bv.getLsbD 0
  let t := n.bv.getLsbD 4
  ok (pack (RustYmm.prod (if s then (reg a).2 else (reg a).1) (if t then (reg b).2 else (reg b).1)))
end core.core_arch.x86

def core.core_arch.x86_64.sse2._mm_cvtsi128_si64 (a : __m128i) : Result I64 := ok ⟨(reg a).1.bv⟩
end
end RustXmm
