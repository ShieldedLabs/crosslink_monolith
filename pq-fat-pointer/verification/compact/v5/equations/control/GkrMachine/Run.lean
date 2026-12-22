module
public import GkrMachine.Adapter

/-! Discharge the linear callback contract using the reduction weights
    already returned by the accepted physical sumcheck. -/
@[expose] public section
namespace RustGkrControl.Machine
open Aeneas Aeneas.Std Result WP FlatSpec FlatProtocol
open Compact.Portable Compact.Portable.NativeInitial
open RustReduction (value)
open RustGkrTape (weight)
noncomputable section

variable {k active : Nat} {raw : Bytes} {b last c : Cursor} {t : ops.Transcript}
    {rho : ops.F192} {xs : List ops.F192} {all pre rest : List Event}
    {r : RustReduction.Reduction}

def verify (cpu : Backend) (t : ops.Transcript) (r : RustReduction.Reduction) (a : ops.F192) :=
  @RustGkrControl.verify_scaled (callbacks cpu) t r a

/-- The backend equality concerns the arithmetic models, before we
    restrict their native use to the supported table and vector sizes. -/
theorem callbacks_eq : callbacks .x86 = callbacks .apple := by
  have sameTables : table .x86 = table .apple := by
    funext r g m b xof
    cases xof with
    | false => rw [tables,tables]
    | true => rfl
  have sameChecks : check .x86 = check .apple := by
    funext l p s
    simp only [check,evaluate,visit_ok]
  rw [callbacks,callbacks,sameTables,sameChecks]

/-- The two instantiated modeled controllers return the exact same
    Aeneas effect, including the result and post-transcript. -/
theorem same (t : ops.Transcript) (r : RustReduction.Reduction) (a : ops.F192) :
    verify .x86 t r a = verify .apple t r a := by
  rw [verify,verify,callbacks_eq]

theorem run (cpu : Backend) (a : ops.F192) (lower : 1 ≤ k) (upper : k ≤ 1024)
    (h : RustStackTape.Cut (shape k) b last c all pre rest)
    (live : Live raw t c)
    (accepted : RustStackTape.Exit (shape k) raw last all rho xs rest (.Ok r) t)
    (weightEq : value a = weight active (r.point.val.map value)) :
    verify cpu t r a ⦃ out =>
      ∃ q d tail, RustGkrTape.Cut (shape k) c last d rest q tail ∧
        Answer raw d r q Algebra.tables active (value rho) out.1 out.2 ∧
        Exit Algebra.tables (shape k) active raw last all tail out.1 out.2 ⦄ := by
  let _ := callbacks cpu
  exact RustGkrControl.run a h live accepted (capacity k lower upper) weightEq
    (linear cpu (r := r) (rho := rho) accepted.2.2.2.1)

end
end RustGkrControl.Machine
