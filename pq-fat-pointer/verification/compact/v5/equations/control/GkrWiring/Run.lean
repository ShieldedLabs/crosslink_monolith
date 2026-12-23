module
public import GkrWiring.Adapter

/-! Discharge the linear callback contract using the reduction weights
    already returned by the accepted physical sumcheck. -/
@[expose] public section
namespace RustGkrControl.Physical
open Aeneas Aeneas.Std Result WP FlatSpec FlatProtocol
open Compact.Portable Compact.Portable.NativeInitial
open RustReduction (value)
open RustGkrTape (weight)
noncomputable section

variable {k active : Nat} {raw : Bytes} {b last c : Cursor} {t : ops.Transcript}
    {rho : ops.F192} {xs : List ops.F192} {all pre rest : List Event}
    {r : RustReduction.Reduction}

def verify (t : ops.Transcript) (r : RustReduction.Reduction) (a : ops.F192) :=
  @RustGkrControl.verify_scaled callbacks t r a

theorem run (a : ops.F192) (lower : 1 ≤ k) (upper : k ≤ 1024)
    (h : RustStackTape.Cut (shape k) b last c all pre rest)
    (live : Live raw t c)
    (accepted : RustStackTape.Exit (shape k) raw last all rho xs rest (.Ok r) t)
    (weightEq : value a = weight active (r.point.val.map value)) :
    verify t r a ⦃ out =>
      ∃ q d tail, RustGkrTape.Cut (shape k) c last d rest q tail ∧
        Answer raw d r q Algebra.tables active (value rho) out.1 out.2 ∧
        Exit Algebra.tables (shape k) active raw last all tail out.1 out.2 ⦄ := by
  let _ := callbacks
  exact RustGkrControl.run a h live accepted (capacity k lower upper) weightEq
    (linear (r := r) (rho := rho) accepted.2.2.2.1)

end
end RustGkrControl.Physical
