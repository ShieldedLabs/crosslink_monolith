module
import all TapeBufferReader
public import ReaderGeometry
public import PhysicalKernel
public import PositionRoute

/-!
Substitute the translated geometry and sampled positions. Agreement
uses the existing route and equation backend. Native replay, conversion,
query-count lookup and equation correspondence remain separate obligations.
-/
@[expose] public section
namespace Compact.Portable.GeometryKernel
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatProtocol FlatContract TapeBuffer PhysicalTape
set_option maxHeartbeats 650000

/-- Feed all six fields into the front budget and the route.
    Invalid counts stop before any bytes are consumed. -/
def replayMachine (n : Usize) (seed : Root) (p : Slice U8) : Result (Option (List Event)) := do
  let raw ← RustGeometry.shape n
  match raw.map ReaderGeometry.unpack with
  | none => ok none
  | some g =>
    let start ← PhysicalKernel.startup g seed p
    let out ← execute (PositionRoute.route g) start
    ok (PhysicalKernel.finish out)

theorem replayMachine_eq (n : Usize) (seed : Root) (p : Slice U8) :
    replayMachine n seed p = PhysicalKernel.replay n.val seed p := by
  obtain ⟨g,eq,agrees⟩ := TapeBufferReader.found (ReaderGeometry.shape_exact n)
  unfold replayMachine PhysicalKernel.replay
  simp only [PositionRoute.route_eq]
  rw [eq,bind_ok,agrees,ReaderGeometry.expected]
  by_cases valid : 1 ≤ n.val ∧ n.val ≤ 1024 <;> simp [valid]

theorem replayMachine_exact (n : Usize) (seed : Root) (p : Slice U8) :
    replayMachine n seed p ⦃ out => out = readFrom n.val (rootBytes seed) (bytes p) ⦄ := by
  rw [replayMachine_eq]
  exact PhysicalKernel.replay_exact _ _ _

def kernel : RustRoster.Kernel Unit (List Event) where
  read := replayMachine
  equations := leanKernel.equations

theorem kernel_eq : kernel = PhysicalKernel.kernel := by
  unfold kernel PhysicalKernel.kernel
  congr 1
  funext n seed p
  exact replayMachine_eq n seed p

theorem kernel_laws : Laws kernel (fun _ => Eq) := kernel_eq.symm ▸ PhysicalKernel.kernel_laws

theorem kernel_agreement (c : Config) (r : Request) : run kernel c r = reference c r :=
  agreement kernel_laws c r

theorem kernel_refines : Refines candidate slice64 (run kernel) :=
  portable_refines kernel_laws _

end Compact.Portable.GeometryKernel
