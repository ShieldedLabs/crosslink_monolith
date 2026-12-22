module
import all Init.Control.State
import all Init.Control.Option
import all PhysicalTape
public import PositionRoute
public import PositionLoop

/-!
Execute the translated position loops on the physical tape. A sample
first consumes a pending challenge if present. Its event records the full
value, while the Rust word interface only requires its low 192 bits.
-/
@[expose] public section
namespace Compact.Portable.PositionMachine
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP
open FlatProtocol PhysicalTape
set_option maxHeartbeats 950000

def adapter : RustGeometry.Sampler State where
  sample_words t := do
    let q ← execute sample t
    match q with
    | some (x,u) => ok (ReaderPositions.limbs x,u)
    | none => fail .panic

def boundary (x : Result (PositionLoop.Reply State (List Nat))) :
    Result (Option (List Nat × State)) := do
  let (out,u) ← x
  match out with
  | .Ok qs => ok (some (qs,u))
  | .Err _ => ok none

/-- The adapter's empty-sample branch is unreachable in both physical
    sampler cases, even with no bounds on the cached challenge. -/
theorem sample_eq (t : State)
    (k : TapeDigest.Triple → State → Result (PositionLoop.Reply State (List Nat))) :
    boundary (do let (x,u) ← adapter.sample_words t; k x u) = (do
      let o ← execute sample t
      match o with
      | none => ok none
      | some (x,u) => boundary (k (ReaderPositions.limbs x) u)) := by
  cases hg : t.ground <;>
    simp only [boundary,adapter,sample,exec_primitive,hg,Aeneas.Std.bind_assoc,bind_ok]
  · apply congrArg (Aeneas.Std.bind _)
    funext q
    rcases q with ⟨_,_⟩
    simp only [uncurry_apply_pair,bind_ok]
  · rfl

theorem limbs (x d n : Nat) (pos : 0 < d) (take : n ≤ 192/d) :
    PositionBits.indices (PositionLoop.scalar (ReaderPositions.limbs x)) d n =
      PositionBits.indices x d n := by
  unfold PositionBits.indices
  apply List.map_congr_left
  intro j hj
  have bound := List.mem_range'.mp hj
  simp only [PositionLoop.scalar,ReaderPositions.limbs,TapeScalar.pack,TapeDigest.triple,UScalar.val]
  exact PositionBits.split_low x d j pos (by omega)

theorem play_eq (d c : Nat) (pos : 0 < d) (width : d ≤ 64)
    (is acc : List Nat) (t : State) :
    boundary (PositionLoop.play adapter d c is.length acc t) =
      execute (PositionBits.bounded sample (PositionRoute.read d) d c is acc) t := by
  induction is generalizing acc t with
  | nil =>
    simp only [List.length_nil,PositionLoop.play,boundary,bind_ok,uncurry_apply_pair,
      PositionBits.bounded]
    rfl
  | cons i is ih =>
    rw [List.length_cons,PositionLoop.play,PositionBits.bounded,PhysicalTape.bind_run]
    have callback := sample_eq t (fun x u =>
      PositionLoop.play adapter d c is.length
        (acc ++ PositionBits.indices (PositionLoop.scalar x) d (min (192/d) (c-acc.length))) u)
    rw [callback]
    apply congrArg (Aeneas.Std.bind (execute sample t))
    funext entry
    rcases entry with _ | ⟨x,u⟩
    · rfl
    · simp only [limbs x d _ pos (Nat.min_le_left ..),ih,
        PositionRoute.read_eq d pos width x _ (Nat.min_le_left ..),pure_bind]

def invoke (d c : Usize) : Program (List Nat) :=
  primitive fun t => boundary (PositionLoop.observe (RustGeometry.positions adapter t d c))

/-- Exact equality, including invalid depths, zero count, repeated queries,
    the shortened last batch and updated physical challenge cache. -/
theorem invoke_eq (v : FlatProtocol.Level) (d c : Usize)
    (hd : d.val = v.depth) (hc : c.val = v.count) :
    invoke d c = PositionRoute.positions v := by
  have eq (t : State) : execute (invoke d c) t = execute (PositionRoute.positions v) t := by
    rw [invoke,exec_primitive,PositionLoop.positions_eq,PositionLoop.expected,hd,hc]
    by_cases valid : 0 < v.depth ∧ v.depth ≤ 64
    · let b := 192/v.depth
      have same := play_eq v.depth v.count valid.1 valid.2
        (List.range' 0 ((v.count+b-1)/b)) [] t
      rw [List.length_range'] at same
      simpa [PositionRoute.positions,guard,valid,b] using same
    · simp [PositionRoute.positions,guard,valid,boundary,PhysicalTape.reject]
  exact funext eq

theorem invoke_exact (v : FlatProtocol.Level) (d c : Usize)
    (hd : d.val = v.depth) (hc : c.val = v.count) :
    Sim (invoke d c) (FlatProtocol.positions v) := by
  rw [invoke_eq v _ _ hd hc]
  exact PositionRoute.positions_exact v

/-- At a supported level the sole position buffer requests at most 226
    eight-byte entries. This is its data size, excluding allocator metadata. -/
theorem storage (g : Shape) (small : g.mu ≤ 30) (v : FlatProtocol.Level)
    (atLevel : v ∈ levels g) : 8 * v.count ≤ 1808 := by
  have bounds := PositionRoute.level_bounds g small v atLevel
  omega

end Compact.Portable.PositionMachine
