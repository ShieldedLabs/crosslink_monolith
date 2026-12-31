module
public import Controller
public import PhaseAdapter

/-!
The extracted Rust driver runs with the translated signer geometry,
prefix and per-level controllers, and the translated index calculations.
The outer level traversal, parts of the callbacks, query table lookup
and equation evaluator remain Lean code.
-/
@[expose] public section
namespace Compact.Portable.CompositeKernel
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatProtocol FlatContract

def kernel := Controller.kernel PhaseAdapter.adapter

theorem kernel_eq : kernel = PhysicalKernel.kernel :=
  Controller.kernel_eq PhaseAdapter.adapter PhaseAdapter.laws

theorem replay_eq (n : Usize) (seed : Root) (p : Slice U8) :
    kernel.read n seed p = PhysicalKernel.replay n.val seed p :=
  Controller.replay_eq PhaseAdapter.adapter PhaseAdapter.laws n seed p

theorem replay_exact (n : Usize) (seed : Root) (p : Slice U8) :
    kernel.read n seed p ⦃ out => out = readFrom n.val (rootBytes seed) (bytes p) ⦄ :=
  Controller.replay_exact PhaseAdapter.adapter PhaseAdapter.laws n seed p

theorem kernel_laws : Laws kernel (fun _ => Eq) :=
  kernel_eq.symm ▸ PhysicalKernel.kernel_laws

theorem kernel_agreement (c : Config) (r : Request) : run kernel c r = reference c r :=
  agreement kernel_laws c r

theorem kernel_refines : Refines candidate slice64 (run kernel) :=
  portable_refines kernel_laws _

end Compact.Portable.CompositeKernel
