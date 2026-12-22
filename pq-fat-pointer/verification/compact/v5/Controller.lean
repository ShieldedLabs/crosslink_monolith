module
import all Init.Control.State
import all Init.Control.Option
import all TapeBufferReader
public import IntroRoute
public import LevelPlan
public import PhaseRoute

/-!
The schedule for v5. The controller receives the translated packed fields,
including the original count, once at each index. The initial root is read
before the prefix, and each non-final root is passed to the next phase.
The outer list traversal and the mapping of callbacks remain Lean code.
-/
@[expose] public section
namespace Compact.Portable.Controller
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatProtocol FlatContract PhysicalTape
set_option maxHeartbeats 850000

variable {E : Type} (reader : FlatProtocol.Level → PhaseRoute.Reader E)
variable (laws : ∀ v, PhaseRoute.Laws (reader v) v)

def phases : List LevelPlan.Entry → Bytes → Program Unit
  | [], _ => pure ()
  | e :: es, root => do
    let next ← PhaseRoute.invoke (reader e.view.1) root e.data e.count
    phases es (next.getD root)

include laws in
theorem phases_eq (es : List LevelPlan.Entry)
    (h : ∀ e ∈ es, PhasePlan.Matches e.view.1 e.data e.count) (root : Bytes) :
    phases reader es root =
      PhysicalRoute.phases (es.map fun e => e.view.1) root := by
  induction es generalizing root with
  | nil => rfl
  | cons e es ih =>
    rw [phases,List.map_cons]
    simp only [ih (fun x hx => h x (List.mem_cons_of_mem _ hx))]
    exact PhaseRoute.physical_eq (laws _) _ _ _ (h e (by simp)) _

theorem row (g : Shape) (es : List LevelPlan.Entry)
    (range : 18 ≤ g.mu ∧ g.mu ≤ 30) (width : 1 ≤ g.lanes ∧ g.lanes ≤ 64)
    (eq : es.map LevelPlan.Entry.view = (queries g.mu).zipIdx.map (LevelPlan.expected g))
    (e : LevelPlan.Entry) (he : e ∈ es) :
    PhasePlan.Matches e.view.1 e.data e.count := by
  obtain ⟨i,hi⟩ := List.mem_iff_getElem?.mp he
  obtain ⟨v,hv,view⟩ := LevelPlan.indexed g es eq i e hi
  rw [view]
  exact PhasePlan.of_index e.data e.count g i v range width hv view

def route (g : Shape) (es : List LevelPlan.Entry) : Program Unit := do
  let root ← block g.mu
  IntroRoute.guarded g
  phases reader es root

include laws in
theorem route_eq (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024) (es : List LevelPlan.Entry)
    (eq : es.map LevelPlan.Entry.view =
      (queries (shape k).mu).zipIdx.map (LevelPlan.expected (shape k))) :
    route reader (shape k) es = PhysicalRoute.route (shape k) := by
  obtain ⟨r,w⟩ := ReaderLevel.signer_bounds k lo hi
  simp only [route,PhysicalRoute.route,IntroRoute.guarded_eq k lo hi,
    phases_eq reader laws es (row _ _ r w eq),LevelPlan.ordered _ es eq]

/-- Construct the finite level table once and replay a physical reader.
    A bad signer count rejects before executing any transcript callback. -/
def replay (n : Usize) (seed : Root) (p : Slice U8) : Result (Option (List Event)) := do
  let raw ← RustGeometry.shape n
  match raw.map ReaderGeometry.unpack with
  | none => ok none
  | some g =>
    let es ← LevelPlan.build g (queries g.mu)
    let start ← PhysicalKernel.startup g seed p
    let out ← execute (route reader g es) start
    ok (PhysicalKernel.finish out)

include laws in
theorem replay_eq (n : Usize) (seed : Root) (p : Slice U8) :
    replay reader n seed p = PhysicalKernel.replay n.val seed p := by
  obtain ⟨g,eq,agrees⟩ := TapeBufferReader.found (ReaderGeometry.shape_exact n)
  unfold replay PhysicalKernel.replay
  rw [eq,bind_ok,agrees,ReaderGeometry.expected]
  by_cases valid : 1 ≤ n.val ∧ n.val ≤ 1024
  · obtain ⟨r,w⟩ := ReaderLevel.signer_bounds n.val valid.1 valid.2
    obtain ⟨es,start,levelsEq⟩ := LevelPlan.build_exact _ r w
    simp only [ite_eq_left valid,start,bind_ok,route_eq reader laws _ valid.1 valid.2 es levelsEq]
  · simp [valid]

include laws in
theorem replay_exact (n : Usize) (seed : Root) (p : Slice U8) :
    replay reader n seed p ⦃ out => out = readFrom n.val (rootBytes seed) (bytes p) ⦄ := by
  rw [replay_eq reader laws]
  exact PhysicalKernel.replay_exact _ _ _

def kernel : RustRoster.Kernel Unit (List Event) where
  read := replay reader
  equations := leanKernel.equations

include laws in
theorem kernel_eq : kernel reader = PhysicalKernel.kernel := by
  unfold kernel PhysicalKernel.kernel
  congr 1
  funext n seed p
  exact replay_eq reader laws n seed p

end Compact.Portable.Controller
