module
public import RustEntry.Funs
public import NativeSolverEntry

@[expose] public section
namespace NamedRoster.PublicVerifier
open Aeneas Aeneas.Std Result WP RustPilot
open RustEquations (SecondPass)
open RustEntry

theorem parameters : bytes v5.PARAMETERS.to_slice = [1,1,0,0] := by
  unfold v5.PARAMETERS
  rfl

theorem contextual (s : SecondPass) (check : Solver.Input → Bytes → Option FirstPass.Observation)
    (remaining : NativeSolverEntry.SecondLaw s check)
    (expected : Slice U8) (pin : Bool) (st packet : Slice U8) :
    @v5.verify_for s expected pin st packet ⦃ out =>
      out = Driver.verifyFor (NativeSolverEntry.reference check) 5 1 [1,1,0,0]
        (bytes expected) pin (bytes st) (bytes packet) ⦄ := by
  unfold v5.verify_for
  rw [lift, bind_ok, ← parameters]
  exact Driver.verify_for_reached (NativeSolverEntry.correspondence s check remaining)
    5#usize 1#usize v5.PARAMETERS.to_slice expected pin st packet

theorem standalone (s : SecondPass) (check : Solver.Input → Bytes → Option FirstPass.Observation)
    (remaining : NativeSolverEntry.SecondLaw s check) (st packet : Slice U8) :
    @v5.verify s st packet ⦃ out =>
      out = Driver.verify (NativeSolverEntry.reference check) 5 1 [1,1,0,0] (bytes st) (bytes packet) ⦄ := by
  unfold v5.verify
  rw [lift, bind_ok, ← parameters]
  exact Driver.verify_reached (NativeSolverEntry.correspondence s check remaining)
    5#usize 1#usize v5.PARAMETERS.to_slice st packet

end NamedRoster.PublicVerifier
