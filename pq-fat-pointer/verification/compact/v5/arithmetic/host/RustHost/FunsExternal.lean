module
public import RustHost.Types
public import RustField.Equations
@[expose] public section
open Aeneas Aeneas.Std Result

/-- Select a 64-bit lane of a 128-bit register. -/
def RustHost.lane (x : U128) (high : Bool) : U64 :=
  if high then ⟨(x.bv >>> 64).setWidth 64⟩ else ⟨x.bv.setWidth 64⟩

/-- The two immediate bits select the lanes for one carry-less multiply. -/
@[rust_fun "core::core_arch::x86::pclmulqdq::_mm_clmulepi64_si128"]
def core.core_arch.x86.pclmulqdq._mm_clmulepi64_si128 (imm : I32) (x y : U128) :
    Result U128 :=
  let a := RustHost.lane x (imm.bv.getLsbD 0)
  let b := RustHost.lane y (imm.bv.getLsbD 4)
  ok ⟨BitVec.ofNat 128 (ScalarBridge.cl a.val b.val 64)⟩

@[rust_fun "core::core_arch::x86_64::sse2::_mm_cvtsi64_si128"]
def core.core_arch.x86_64.sse2._mm_cvtsi64_si128 (x : I64) : Result U128 :=
  ok ⟨x.bv.setWidth 128⟩

/-- The single transmute in this extraction reinterprets the same
128 register bits as a little-endian u128. -/
@[rust_fun "core::intrinsics::transmute"]
def core.intrinsics.transmute (_dst : Type) (x : U128) : Result U128 := ok x
