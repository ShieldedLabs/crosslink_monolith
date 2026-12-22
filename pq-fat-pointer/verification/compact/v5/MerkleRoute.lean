module
import all Init.Control.State
import all Init.Control.Option
public import ReaderLevel
public import MerkleSample

/-! Substitute storage-aware checked openings at both phase call sites
    on the entire supported schedule. -/
@[expose] public section
namespace Compact.Portable.MerkleFrontier
open FlatSpec FlatProtocol PhysicalTape

set_option maxHeartbeats 1400000

def post (v : FlatProtocol.Level) (root : Bytes) : Program Unit := do
  let qs ← PositionRoute.query v
  draws 1
  logged v root (if v.folds == 6 then 64 else v.words) qs

def terminal (v : FlatProtocol.Level) (root : Bytes) : Program Unit := do
  let qs ← PositionRoute.query v
  logged v root v.words qs

def phases : List FlatProtocol.Level → Bytes → Program Unit
  | [],_ => pure ()
  | v::vs,root => do
    PhysicalTape.rounds v.folds 2
    if v.final then
      nextValues (2^v.remaining)
      terminal v root
      PhysicalTape.rounds v.remaining 2
      phases vs root
    else
      let next ← block v.remaining
      post v root
      phases vs next

theorem width_bound (g : Shape) (width : g.lanes ≤ 64)
    (v : FlatProtocol.Level) (member : v ∈ levels g) :
    v.words ≤ (if v.folds == 6 then 64 else v.words) := by
  obtain ⟨⟨n,i⟩,_,rfl⟩ := List.mem_map.mp member
  by_cases h : i = 0 <;> simp [h,width]

theorem post_eq (g : Shape) (small : g.mu ≤ 30) (width : g.lanes ≤ 64)
    (v : FlatProtocol.Level) (root : Bytes) (member : v ∈ levels g) :
    post v root = PositionRoute.post v root := by
  obtain ⟨lo,hi,count,_⟩ := PositionRoute.level_bounds g small v member
  exact sampled_open v root (v.folds == 6) _ (draws 1) ⟨lo,by omega⟩ count rfl
    (width_bound g width v member)

theorem terminal_eq (g : Shape) (small : g.mu ≤ 30)
    (v : FlatProtocol.Level) (root : Bytes) (member : v ∈ levels g) :
    terminal v root = (do
      let qs ← PositionRoute.query v
      PhysicalChecks.openRows v root false qs) := by
  obtain ⟨lo,hi,count,_⟩ := PositionRoute.level_bounds g small v member
  simpa only [pure_bind,terminal] using
    sampled_open v root false v.words (pure ()) ⟨lo,by omega⟩ count rfl le_rfl

theorem phases_eq (g : Shape) (small : g.mu ≤ 30) (width : g.lanes ≤ 64)
    (vs : List FlatProtocol.Level) (root : Bytes) (inside : ∀ v ∈ vs, v ∈ levels g) :
    phases vs root = PositionRoute.phases vs root := by
  induction vs generalizing root with
  | nil => rfl
  | cons v vs ih =>
    have here := inside v (by simp)
    have rest : ∀ x ∈ vs, x ∈ levels g := fun x h => inside x (List.mem_cons_of_mem _ h)
    rw [phases,PositionRoute.phases]
    simp only [post_eq g small width v _ here,terminal_eq g small v _ here,bind_assoc,ih _ rest]

def route (g : Shape) : Program Unit := do
  let root ← block g.mu
  PhysicalRoute.mainBody g
  phases (levels g) root

theorem route_eq (g : Shape) (small : g.mu ≤ 30) (width : g.lanes ≤ 64) :
    route g = PhysicalRoute.route g := by
  rw [← PositionRoute.route_eq]
  simp only [route,PositionRoute.route,phases_eq g small width (levels g) _ (fun _ h => h)]

/-- Both row callbacks use the storage-aware algorithm, including their
    event projection. The body and sampler are still the existing models. -/
theorem route_exact (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024) :
    Clean (route (shape k)) (schedule (shape k)) := by
  obtain ⟨⟨_,small⟩,⟨_,width⟩⟩ := ReaderLevel.signer_bounds k lo hi
  rw [route_eq _ small width]
  exact PhysicalRoute.route_exact _ small

end Compact.Portable.MerkleFrontier
