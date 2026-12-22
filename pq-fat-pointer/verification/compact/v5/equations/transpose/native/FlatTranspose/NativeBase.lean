module
public import FlatTranspose.Forward
public import RustMixed.Merge
@[expose] public section
namespace FlatTranspose
open ScalarBridge FlatProtocol Aeneas Aeneas.Std Result
noncomputable section

def toY (x : E) : RustYmm.field.gf2_64x3.F192 := ⟨x.c0,x.c1,x.c2⟩
def toN (x : E) : RustNeon.field.gf2_64x3.F192 := ⟨x.c0,x.c1,x.c2⟩

theorem xmul (a b : E) :
    RustXmm.mul (RustMixed.toX a) (RustMixed.toX b) = ok (RustMixed.toX (a*b)) := by
  obtain ⟨r,hr,hs⟩ := RustXmm.mul_correct (RustMixed.toX a) (RustMixed.toX b)
  have e : RustXmm.toE r = a*b := scalar_inj _ _ (hs.trans (s_mul a b).symm)
  rw [hr, ← e]
  rfl

theorem nmul (a b : E) : RustNeon.mul (toN a) (toN b) = ok (toN (a*b)) := by
  obtain ⟨r,hr,hs⟩ := RustNeon.mul_correct (toN a) (toN b)
  have e : RustNeon.toE r = a*b := scalar_inj _ _ (hs.trans (s_mul a b).symm)
  rw [hr, ← e]
  rfl

theorem yresult (a b : E) : RustYmm.result (toY a) (toY b) = toY (a*b) := by
  have h := RustYmm.result_times (toY a) (toY b)
  exact congrArg toY h

theorem nresult (a b : E) : RustNeon.result (toN a) (toN b) = toN (a*b) := by
  have h := RustNeon.result_eq (toN a) (toN b)
  exact congrArg toN (scalar_inj _ _ (h.trans (s_mul a b).symm))

end
end FlatTranspose
