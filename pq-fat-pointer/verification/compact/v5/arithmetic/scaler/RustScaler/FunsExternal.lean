module
public import RustScaler.Types
public import RustField.Equations
@[expose] public section
namespace RustScaler
open Aeneas Aeneas.Std Result
def toE (x : field.E) : ScalarBridge.E := ⟨x.c0,x.c1,x.c2⟩
def ofE (x : ScalarBridge.E) : field.E := ⟨x.c0,x.c1,x.c2⟩

/-- Reuse the checked multiplication body. -/
noncomputable def field.E.Insts.CoreOpsArithMulEE.mul (a b : field.E) : Result field.E := do
  let x ← RustField.mul (toE a) (toE b)
  ok (ofE x)

/-- Mark calls outside the plain-scaler fragment as failed. Successful
results therefore exclude any calls to the table constructor or lookup. -/
def field.Scaled.new (_r : field.E) : Result field.Scaled := fail .panic
def field.Scaled.mul (_table : field.Scaled) (_x : field.E) : Result field.E := fail .panic
end RustScaler
