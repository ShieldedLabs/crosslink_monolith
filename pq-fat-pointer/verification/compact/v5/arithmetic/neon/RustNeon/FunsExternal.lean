module
public import RustNeon.Types
public import RustApple.FunsExternal
@[expose] public section
open Aeneas Aeneas.Std Result
open core.core_arch.arm_shared.neon

namespace core.core_arch.aarch64.neon.generated

def veor3q_u64 (a b c : uint64x2_t) : Result uint64x2_t :=
  ok (a.1 ^^^ b.1 ^^^ c.1, a.2 ^^^ b.2 ^^^ c.2)
def vmull_high_p64 (a b : poly64x2_t) : Result U128 := vmull_p64 a.2 b.2
def vreinterpretq_p64_u64 (a : uint64x2_t) : Result poly64x2_t := ok a
def vzip1q_u64 (a b : uint64x2_t) : Result uint64x2_t := ok (a.1,b.1)

end core.core_arch.aarch64.neon.generated
namespace core.core_arch.arm_shared.neon.generated

def vcombine_u64 (a b : uint64x1_t) : Result uint64x2_t := ok (a,b)
def vcreate_u64 (a : U64) : Result uint64x1_t := ok a
def vdupq_n_u64 (a : U64) : Result uint64x2_t := ok (a,a)
def veorq_u64 (a b : uint64x2_t) : Result uint64x2_t := ok (a.1 ^^^ b.1,a.2 ^^^ b.2)
def vextq_u64 (n : I32) (a b : uint64x2_t) : Result uint64x2_t :=
  if n = 0#i32 then ok a else if n = 1#i32 then ok (a.2,b.1) else fail .panic
def vgetq_lane_u64 (n : I32) (a : uint64x2_t) : Result U64 :=
  if n = 0#i32 then ok a.1 else if n = 1#i32 then ok a.2 else fail .panic

end core.core_arch.arm_shared.neon.generated

/-- Sole transmute instance reached by the Apple F192 extraction. -/
def RustNeon.core.intrinsics.transmute (_dst : Type) (x : U128) : Result uint64x2_t :=
  ok (⟨x.bv.setWidth 64⟩,⟨(x.bv >>> 64).setWidth 64⟩)
