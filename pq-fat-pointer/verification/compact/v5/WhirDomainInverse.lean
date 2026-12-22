module
import all TapeBufferReader
public import WhirDomainField

/-! Every checked inverse follows the same squaring/multiplication chain
    as WhirGlue.inverse. This is an equality of computations for all u64
    inputs, including zero. -/
@[expose] public section
namespace Compact.Portable.WhirDomain
open Aeneas Aeneas.Std Result WP WhirGlue RustCheckedDomain
set_option maxHeartbeats 1200000
set_option maxRecDepth 2300
noncomputable section

private theorem sq_shift (x : U64) (n : Nat) :
    WhirGlue.sq (square x) n = WhirGlue.sq x (n+1) := by
  induction n with
  | zero => rfl
  | succ n ih => exact congrArg square ih

theorem square_loop (x : U64) (n : U32) :
    checked_domain.sq_loop x n = ok (WhirGlue.sq x n.val) := by
  rw [checked_domain.sq_loop]
  split
  · have positive : 1 ≤ n.val := by scalar_tac
    obtain ⟨m,dec,hm⟩ := TapeBufferReader.found
      (U32.sub_spec (x := n) (y := 1#u32) positive)
    have sub : m.val = n.val - 1 := hm.1
    simp only [square_ok,dec,bind_ok,square_loop (square x) m,sq_shift,show m.val+1=n.val by omega]
  · have zero : n.val = 0 := by scalar_tac
    rw [zero]
    rfl
termination_by n.val
decreasing_by omega

theorem chain (x : U64) :
    checked_domain.inverse x = ok (WhirGlue.inverse x) := by
  simp only [checked_domain.inverse,checked_domain.sq,square_loop,k_mul,bind_ok]
  rfl

theorem inverse (x : U64) :
    checked_domain.inverse x ⦃ y => y.val = FlatProtocol.Algebra.inverse x.val ⦄ := by
  rw [chain,spec_ok]
  exact WhirGlue.inverse_eq x

end
end Compact.Portable.WhirDomain
