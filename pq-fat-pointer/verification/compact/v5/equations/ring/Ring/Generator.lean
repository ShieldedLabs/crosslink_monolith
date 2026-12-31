module
public import Ring.FunsExternal
@[expose] public section
namespace RustRing
open ScalarBridge Compact.Ring

theorem gen_scalar : scalar gen = 2 := rfl

set_option maxRecDepth 50000 in
set_option maxHeartbeats 6000000 in
theorem generator_fixed : frob 64 gen = gen := by
  apply scalar_inj
  rw [scalar_frob, gen_scalar]
  decide +kernel

end RustRing
