module
import all Init.Control.State
import all Init.Control.Option
public import MerkleLevels

/-! One checked opening. Distinct positions consume one row each.
    Authentication uses the streaming traversal, then responses are
    restored in the original order with all repeated positions. -/
@[expose] public section
namespace Compact.Portable.MerkleFrontier
open FlatSpec PhysicalTape

set_option maxHeartbeats 1600000
set_option maxRecDepth 2048

def image (wide : Bool) (words : Nat) (r : Node) : Node :=
  (r.1, FlatProtocol.Hash.hash "WHIR/leaf" (padded wide words r.2))

def fetch {M : Type → Type} [Monad M] (read : M Bytes) (keys : List Nat) : M (List Node) :=
  keys.mapM fun q => do pure (q, ← read)

def collect {M : Type → Type} [Monad M] (read : M Bytes) (wide : Bool)
    (words : Nat) (keys : List Nat) (start rows0 : List Node) :
    M (List Node × List Node) := do
  let mut leaves := start
  let mut rows := rows0
  for q in keys do
    let row ← read
    let bytes := if wide then List.replicate (8*(64-words)) 0 ++ row else row
    leaves := (q, FlatProtocol.Hash.hash "WHIR/leaf" bytes) :: leaves
    rows := (q,row) :: rows
  return (leaves, rows)

theorem collect_eq {M : Type → Type} [Monad M] [LawfulMonad M] (read : M Bytes)
    (wide : Bool) (words : Nat) (keys : List Nat) (start rows0 : List Node) :
    collect read wide words keys start rows0 = (do
      let rows ← fetch read keys
      pure ((rows.map (image wide words)).reverse ++ start, rows.reverse ++ rows0)) := by
  induction keys generalizing start rows0 with
  | nil => simp [collect, fetch]
  | cons q qs ih =>
    unfold collect fetch at *
    simp only [List.forIn_cons, List.mapM_cons, bind_assoc, pure_bind, ih, List.reverse_cons,
      List.map_cons, List.append_assoc, List.singleton_append, image, padded]

theorem fetch_continue {M : Type → Type} [Monad M] [LawfulMonad M] {A : Type}
    (read : M Bytes) (keys : List Nat) (f g : List Node → M A)
    (same : ∀ rows, indices rows = keys → f rows = g rows) :
    (fetch read keys >>= f) = (fetch read keys >>= g) := by
  induction keys generalizing f g with
  | nil => simpa [fetch] using same [] rfl
  | cons q qs ih =>
    unfold fetch at *
    simp only [List.mapM_cons, bind_assoc, pure_bind]
    apply congrArg (Bind.bind read)
    funext value
    apply ih
    intro rows eq
    apply same
    simp [indices] at *
    exact eq

private theorem known (xs : List Nat) (f : Nat → Option Bytes) (ys : List Bytes)
    (ok : xs.mapM f = some ys) :
    xs.mapM (fun i => PhysicalChecks.lookup (f i)) = (pure ys : Program (List Bytes)) := by
  induction xs generalizing ys with
  | nil =>
    simp at ok
    simp [← ok]
  | cons x xs ih =>
    cases h : f x with
    | none => simp [List.mapM_cons, h] at ok
    | some v =>
      cases k : xs.mapM f with
      | none => simp [List.mapM_cons, h, k] at ok
      | some rest =>
        have eq : PhysicalChecks.lookup (some v) = pure v := rfl
        simp [List.mapM_cons, h, k] at ok
        simp [List.mapM_cons, h, eq, ih rest k, ← ok]

def opening (v : FlatProtocol.Level) (root : Bytes) (wide : Bool)
    (qs : List Nat) : Program Unit := do
  let rows ← fetch (PhysicalChecks.back (PhysicalChecks.row (8*v.words))) (positions qs)
  let good ← checkedRoot root v.depth (rows.map (image wide v.words))
  guard good
  PhysicalChecks.record (.opening v qs (qs.map (pick rows)))

theorem reference_rows (v : FlatProtocol.Level) (root : Bytes) (wide : Bool)
    (qs : List Nat) :
    PhysicalChecks.openRows v root wide qs = (do
      let (leaves, rows) ← collect (PhysicalChecks.back (PhysicalChecks.row (8*v.words)))
        wide v.words (positions qs) [] []
      let nodes ← climbed 0 v.depth leaves.reverse
      guard (nodes == [(0,root)])
      let answers ← qs.mapM fun q => PhysicalChecks.lookup (rows.lookup q)
      PhysicalChecks.record (.opening v qs answers)) := by
  simp only [PhysicalChecks.openRows, collect, climbed, positions,
    _root_.Std.Legacy.Range.forIn_eq_forIn_range', _root_.Std.Legacy.Range.size,
    Nat.sub_zero, Nat.add_sub_cancel, Nat.div_one, bind_assoc, pure_bind]

theorem opening_eq (v : FlatProtocol.Level) (root : Bytes) (wide : Bool) (qs : List Nat)
    (nonempty : qs ≠ []) (inside : ∀ q ∈ qs, q < 2^v.depth) :
    opening v root wide qs = PhysicalChecks.openRows v root wide qs := by
  rw [reference_rows, collect_eq]
  simp only [opening, bind_assoc, pure_bind, List.append_nil, List.reverse_reverse]
  apply fetch_continue
  intro rows keys
  have start : Frontier v.depth (rows.map (image wide v.words)) := by
    apply selected _ nonempty inside
    simpa [indices, image, Function.comp_def] using keys
  rw [climb_eq root 0 _ _ start, known _ _ _ (restore_pick rows qs keys)]
  simp only [bind_assoc, pure_bind]

theorem opening_exact (v : FlatProtocol.Level) (root : Bytes) (wide : Bool) (qs : List Nat)
    (nonempty : qs ≠ []) (inside : ∀ q ∈ qs, q < 2^v.depth) :
    Sim (opening v root wide qs) (FlatProtocol.openRows v root wide qs) := by
  rw [opening_eq v root wide qs nonempty inside]
  exact PhysicalChecks.rows_exact v root wide qs

end Compact.Portable.MerkleFrontier
