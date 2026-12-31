module
public import RustActive.Types
public import RustXmm.Bridge
@[expose] public section
namespace RustActive
open Aeneas Aeneas.Std Result ScalarBridge
open field.gf2_64x3

def toE (a : F192) : E := ⟨a.c0,a.c1,a.c2⟩
def ofE (a : E) : F192 := ⟨a.c0,a.c1,a.c2⟩

noncomputable def field.gf2_64x3.F192.Insts.CoreOpsArithMulF192F192.mul (a b : F192) : Result F192 := do
  let r ← RustXmm.mul ⟨a.c0,a.c1,a.c2⟩ ⟨b.c0,b.c1,b.c2⟩
  ok ⟨r.c0,r.c1,r.c2⟩
end RustActive
