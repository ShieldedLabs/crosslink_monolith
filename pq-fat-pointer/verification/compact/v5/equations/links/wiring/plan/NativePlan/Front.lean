module
public import NativePlan.Fixed
@[expose] public section
namespace NativePlan
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup RustCall FlatProtocol PlanCost
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 500000

def front (newKey : Key) (pk hints : FlatSpec.Bytes) : Flow Unit := do
  let msg ← call 0 48
  fixes msg 4 6 pk
  withKey newKey do
    let salt ← call (1 <<< 54) 32
    let inner ← call 0 32
    copy4 inner 0 salt
    copy4 inner 4 msg
    let digest ← call (2 <<< 54) 32
    copy4 digest 4 inner
    fixes digest 14 4 hints

def specFront (id pk hints : FlatSpec.Bytes) : Model Unit := do
  let msg ← Algebra.call id 0 48
  Algebra.fix msg 4 6 pk
  let salt ← Algebra.call pk (2^54) 32
  let inner ← Algebra.call pk 0 32
  Algebra.copy inner 0 4 salt
  Algebra.copy inner 4 4 msg
  let digest ← Algebra.call pk (2*2^54) 32
  Algebra.copy digest 4 4 inner
  Algebra.fix digest 14 4 hints

theorem front_ok {id pk : FlatSpec.Bytes} {k key : Key}
    (hk : matchesKey k id) (hp : matchesKey key pk) (hints : FlatSpec.Bytes) :
    Align (front key pk hints) (specFront id pk hints) k key 0 4 (fun _ => True) := by
  unfold front specFront
  simp only [Nat.shiftLeft_eq,Nat.one_mul]
  apply seq (call_ok hk (by decide : 0 < 561) 0 48 (by decide) (by decide))
  rintro _ rfl
  apply seq (fixes_ok 0 4 6 pk (by decide) (by decide))
  intro _ _
  apply switch
  apply seq (call_ok hp (by decide : 1 < 561) (2^54) 32 (by decide) (by decide))
  rintro _ rfl
  apply seq (call_ok hp (by decide : 2 < 561) 0 32 (by decide) (by decide))
  rintro _ rfl
  apply seq (copy4_ok 2 0 1 (by decide) (by decide) (by decide))
  intro _ _
  apply seq (copy4_ok 2 4 0 (by decide) (by decide) (by decide))
  intro _ _
  apply seq (call_ok hp (by decide : 3 < 561) (2*2^54) 32 (by decide) (by decide))
  rintro _ rfl
  apply seq (copy4_ok 3 4 2 (by decide) (by decide) (by decide))
  intro _ _
  exact fixes_ok 3 14 4 hints (by decide) (by decide)
end
end NativePlan
