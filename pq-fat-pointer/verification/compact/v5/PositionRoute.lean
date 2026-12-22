module
import all Init.Control.State
import all Init.Control.Option
import all TapeBufferReader
public import PhysicalRoute
public import ReaderPositions

/-!
The Rust leaf-position helper is invoked once per requested position.
The enclosing loop is modeled in Lean. It never evaluates unused positions
at the end of the last draw. It uses the original programmed sampler, including
the cached challenge from the nonce check.
-/
@[expose] public section
namespace Compact.Portable.PositionRoute
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatProtocol PhysicalTape
set_option maxHeartbeats 800000

/-- Every level in the independently specified v5 table is within the Rust
    helper's domain. This also bounds the number of output slots per call. -/
theorem level_bounds (g : Shape) (small : g.mu ≤ 30) (v : FlatProtocol.Level)
    (member : v ∈ levels g) :
    1 ≤ v.depth ∧ v.depth ≤ 25 ∧ 1 ≤ v.count ∧ v.count ≤ 226 := by
  have table : (queries g.mu).length ≤ 6 ∧ ∀ n ∈ queries g.mu, 1 ≤ n ∧ n ≤ 226 := by
    unfold queries
    split <;> decide
  obtain ⟨⟨n,i⟩,hin,rfl⟩ := List.mem_map.mp member
  have lt : i < (queries g.mu).length + 0 := List.snd_lt_of_mem_zipIdx hin
  have count := table.2 n (List.fst_mem_of_mem_zipIdx hin)
  refine ⟨?_,?_,count⟩ <;> dsimp <;> omega

/-- The machine ceiling operation used by the native outer loop agrees
    with the explicit natural-number expression in the independent reader. -/
theorem draw_limit (count depth : Usize) (pos : 0 < depth.val) (width : depth.val ≤ 64) :
    (do let batch ← 192#usize / depth
        core.num.Usize.div_ceil count batch) ⦃ out =>
      out.val = (count.val + 192/depth.val - 1)/(192/depth.val) ⦄ := by
  step as ⟨batch,hb⟩
  have nz : batch.val ≠ 0 := by rw [hb]; exact Nat.ne_of_gt (Nat.div_pos (by omega) pos)
  apply spec_mono (core.num.Usize.div_ceil.spec count batch nz)
  intro out h
  rw [h,Nat.ceilDiv_eq_add_pred_div,hb]

def one (x d j : Nat) : Program Nat := primitive fun t => do
  if h : d ≤ 64 ∧ j < 192 then
    let ans ← RustGeometry.position (ReaderPositions.limbs x)
      (machine d (by unfold fitsWord; scalar_tac))
      (machine j (by unfold fitsWord; scalar_tac))
    ok (ans.map fun q => (q.val,t))
  else ok none

theorem one_eq (x d j : Nat) (pos : 0 < d) (width : d ≤ 64) (full : j < 192/d) :
    one x d j = pure (PositionBits.field x d j) := by
  have hj : j < 192 := Nat.lt_of_lt_of_le full (Nat.div_le_self _ _)
  have hd : fitsWord d := by unfold fitsWord; scalar_tac
  have hi : fitsWord j := by unfold fitsWord; scalar_tac
  obtain ⟨o,eq,h⟩ := TapeBufferReader.found
    (ReaderPositions.challenge x (machine d hd) (machine j hi) pos width full)
  funext t
  change execute (one x d j) t = ok (some (PositionBits.field x d j,t))
  rw [one,exec_primitive,dite_eq_left ⟨width,hj⟩,eq,bind_ok]
  cases o with
  | none => contradiction
  | some q =>
    simp only [Option.map_some,Option.some.injEq,machine_val] at h
    simp only [Option.map_some,h]

def read (d x n : Nat) : Program (List Nat) := (List.range' 0 n).mapM (one x d)

private theorem map_eq (x d : Nat) (pos : 0 < d) (width : d ≤ 64) (is : List Nat)
    (valid : ∀ j ∈ is, j < 192/d) :
    is.mapM (one x d) = pure (is.map (PositionBits.field x d)) := by
  induction is with
  | nil => simp
  | cons i is ih =>
    rw [List.mapM_cons,one_eq _ _ _ pos width (valid i (by simp))]
    rw [ih (fun j h => valid j (List.mem_cons_of_mem _ h))]
    simp

theorem read_eq (d : Nat) (pos : 0 < d) (width : d ≤ 64) (x n : Nat)
    (fits : n ≤ 192/d) : read d x n = pure (PositionBits.indices x d n) := by
  unfold read PositionBits.indices
  apply map_eq _ _ pos width
  intro j h
  have bound := List.mem_range'.mp h
  omega

def positions (v : FlatProtocol.Level) : Program (List Nat) := do
  guard (v.depth > 0 && v.depth ≤ 64)
  let batch := 192 / v.depth
  let draws := (v.count + batch - 1)/batch
  PositionBits.bounded sample (read v.depth) v.depth v.count (List.range' 0 draws) []

/-- Equality as programs, including invalid depths, zero counts, repeated
    indices, the final partial batch and the exact sampler state. -/
theorem positions_eq (v : FlatProtocol.Level) : positions v = PhysicalChecks.positions v := by
  unfold positions PhysicalChecks.positions
  by_cases valid : 0 < v.depth ∧ v.depth ≤ 64
  · simp only [_root_.Std.Legacy.Range.forIn_eq_forIn_range',_root_.Std.Legacy.Range.size,
      Nat.sub_zero,Nat.add_sub_cancel,Nat.div_one]
    have eq := PositionBits.bounded_eq sample (read v.depth) v.depth v.count
      (read_eq v.depth valid.1 valid.2) (List.range' 0 ((v.count + 192/v.depth - 1)/(192/v.depth))) []
    rw [List.reverse_nil,List.take_nil] at eq
    rw [eq]
    rfl
  · simp [guard,valid]

theorem positions_exact (v : FlatProtocol.Level) : Sim (positions v) (FlatProtocol.positions v) := by
  rw [positions_eq]
  exact PhysicalChecks.positions_exact v


def query (v : FlatProtocol.Level) : Program (List Nat) := do
  PhysicalChecks.nonce
  positions v

theorem query_eq (v : FlatProtocol.Level) : query v = PhysicalRoute.query v := by
  rw [query,positions_eq]
  rfl

theorem query_exact (v : FlatProtocol.Level) : Clean (query v) (PhysicalRoute.choose v) := by
  rw [query_eq]
  exact PhysicalRoute.query_exact v

def post (v : FlatProtocol.Level) (root : Bytes) : Program Unit := do
  let qs ← query v
  draws 1
  PhysicalChecks.openRows v root (v.folds == 6) qs

theorem post_eq (v : FlatProtocol.Level) (root : Bytes) :
    post v root = PhysicalRoute.post v root := by
  unfold post PhysicalRoute.post
  rw [query_eq]

/-- Substitute the extracted position decoder at both call sites.
    Leave every other callback and the order of effects unchanged. -/
def phases : List FlatProtocol.Level → Bytes → Program Unit
  | [],_ => pure ()
  | v::vs,root => do
    PhysicalTape.rounds v.folds 2
    if v.final then
      nextValues (2^v.remaining)
      let qs ← query v
      PhysicalChecks.openRows v root false qs
      PhysicalTape.rounds v.remaining 2
      phases vs root
    else
      let next ← block v.remaining
      post v root
      phases vs next

theorem phases_eq (vs : List FlatProtocol.Level) (root : Bytes) :
    phases vs root = PhysicalRoute.phases vs root := by
  induction vs generalizing root with
  | nil => rfl
  | cons v vs ih =>
    rw [phases,PhysicalRoute.phases]
    simp only [query_eq,post_eq,ih]

def route (g : Shape) : Program Unit := do
  let root ← block g.mu
  PhysicalRoute.mainBody g
  phases (levels g) root

theorem route_eq (g : Shape) : route g = PhysicalRoute.route g := by
  simp only [route,PhysicalRoute.route,phases_eq]

theorem route_exact (g : Shape) (bound : g.mu ≤ 30) : Clean (route g) (schedule g) := by
  rw [route_eq]
  exact PhysicalRoute.route_exact g bound

end Compact.Portable.PositionRoute
