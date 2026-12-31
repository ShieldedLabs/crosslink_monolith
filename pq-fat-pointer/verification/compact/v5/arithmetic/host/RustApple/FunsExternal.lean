module
public import RustApple.Types
public import RustField.Equations
@[expose] public section
open Aeneas Aeneas.Std Result

/-- PMULL over the two supplied 64-bit polynomials. -/
@[rust_fun "core::core_arch::aarch64::neon::generated::vmull_p64"]
def core.core_arch.aarch64.neon.generated.vmull_p64 (a b : U64) : Result U128 :=
  ok ⟨BitVec.ofNat 128 (ScalarBridge.cl a.val b.val 64)⟩
