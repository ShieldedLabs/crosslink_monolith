module
import all Init.Control.State
import all Init.Control.Option
import all TapeBufferReader
public import OuterRoute
public import ReaderWhirConfig
public import TwoPass

/-!
Connect the actual translated query-count slice to the translated outer
loop and phases. Physical callbacks still have Lean implementations.
The second pass retains the exact proof suffix and uses the reference
equations. No native arithmetic equivalence is assumed by this instance.
-/
@[expose] public section
namespace Compact.Portable.NativeSchedule
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatProtocol FlatContract PhysicalTape
set_option maxHeartbeats 1000000
set_option maxRecDepth 2048

def route (g : Shape) (counts : Slice Usize) : Program Unit := do
  let root ← block g.mu
  IntroRoute.guarded g
  OuterRoute.phases PhaseAdapter.adapter () g counts root

theorem route_eq (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024) (counts : Slice Usize)
    (same : ReaderWhirConfig.values counts = queries (shape k).mu) :
    route (shape k) counts = PhysicalRoute.route (shape k) := by
  obtain ⟨r,w⟩ := ReaderLevel.signer_bounds k lo hi
  simp only [route,PhysicalRoute.route,IntroRoute.guarded_eq k lo hi,
    OuterRoute.phases_physical PhaseAdapter.adapter () PhaseAdapter.laws _ counts r w same]

def lookup (g : Shape) : Result (Option (Slice Usize)) :=
  if h : fitsWord g.mu then RustWhirConfig.whir.whir_queries (machine g.mu h) 1#usize
  else fail .panic

theorem lookup_exact (g : Shape) (range : 18 ≤ g.mu ∧ g.mu ≤ 30) :
    ∃ counts, lookup g = ok (some counts) ∧
      ReaderWhirConfig.values counts = queries g.mu := by
  have cap : 30 ≤ Usize.max := by scalar_tac
  have fits : fitsWord g.mu := range.2.trans cap
  rw [lookup,dite_eq_left fits]
  obtain ⟨(_|counts),eq,same⟩ := TapeBufferReader.found
    (ReaderWhirConfig.lookup (machine g.mu fits) range)
  · contradiction
  · exact ⟨counts,eq,Option.some.inj same⟩

def replay (n : Usize) (seed : Root) (p : Slice U8) : Result (Option (List Event)) := do
  let raw ← RustGeometry.shape n
  match raw.map ReaderGeometry.unpack with
  | none => ok none
  | some g =>
    let counts ← lookup g
    match counts with
    | none => ok none
    | some q =>
      let start ← PhysicalKernel.startup g seed p
      let out ← execute (route g q) start
      ok (PhysicalKernel.finish out)

theorem replay_eq (n : Usize) (seed : Root) (p : Slice U8) :
    replay n seed p = PhysicalKernel.replay n.val seed p := by
  obtain ⟨g,eq,agrees⟩ := TapeBufferReader.found (ReaderGeometry.shape_exact n)
  unfold replay PhysicalKernel.replay
  rw [eq,bind_ok,agrees,ReaderGeometry.expected]
  by_cases valid : 1 ≤ n.val ∧ n.val ≤ 1024
  · obtain ⟨r,_⟩ := ReaderLevel.signer_bounds n.val valid.1 valid.2
    obtain ⟨counts,start,same⟩ := lookup_exact _ r
    simp only [ite_eq_left valid,start,bind_ok,route_eq _ valid.1 valid.2 counts same]
  · simp [valid]

theorem replay_exact (n : Usize) (seed : Root) (p : Slice U8) :
    replay n seed p ⦃ out => out = readFrom n.val (rootBytes seed) (bytes p) ⦄ := by
  rw [replay_eq]
  exact PhysicalKernel.replay_exact _ _ _

def reader : RustRoster.Kernel Unit (List Event) where
  read := replay
  equations := leanKernel.equations

theorem reader_eq : reader = PhysicalKernel.kernel := by
  unfold reader PhysicalKernel.kernel
  congr 1
  funext n seed p
  exact replay_eq n seed p

theorem reader_laws : Laws reader (fun _ => Eq) :=
  reader_eq.symm ▸ PhysicalKernel.kernel_laws

def kernel := TwoPass.kernel reader

theorem kernel_laws : Laws kernel (Binding.retained (fun _ => Eq)) :=
  TwoPass.kernel_laws reader reader_laws

theorem kernel_agreement (c : Config) (r : Request) : run kernel c r = reference c r :=
  agreement kernel_laws c r

theorem kernel_refines : Refines candidate slice64 (run kernel) :=
  portable_refines kernel_laws _

theorem children (v f : Usize) (args s p t q : Slice U8) :
    RustRoster.check_children kernel v f args s p t q ⦃ yes =>
      yes = true ↔ Pair.Relation (config v f args) ⟨bytes s,bytes t⟩ ⟨bytes p,bytes q⟩ ⦄ :=
  TwoPass.children reader reader_laws v f args s p t q

end Compact.Portable.NativeSchedule
