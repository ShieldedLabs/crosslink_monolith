module
import all Init.Control.State
import all Init.Control.Option
public import MerklePairs
public import MerkleAnswers

/-! Every saved level covers exactly both children of each active
    parent. A sibling lookup for any original occurrence is defined. -/
@[expose] public section
namespace Compact.Portable.MerkleFrontier
open FlatSpec FlatProtocol PhysicalTape

set_option maxHeartbeats 1200000

def children (xs : List Nat) : List Nat := xs.flatMap fun i => [2*i, 2*i+1]

theorem children_mem (xs : List Nat) (q : Nat) :
    q ∈ children xs ↔ q/2 ∈ xs := by
  simp only [children, List.mem_flatMap, List.mem_cons, List.not_mem_nil, or_false]
  constructor
  · rintro ⟨p,hp,h⟩
    rwa [show q/2 = p by omega]
  · intro h
    exact ⟨q/2,h,by omega⟩

theorem children_strict (xs : List Nat) (sorted : xs.Pairwise (· < ·)) :
    (children xs).Pairwise (· < ·) := by
  induction xs with
  | nil => simp [children]
  | cons i xs ih =>
    obtain ⟨first,more⟩ := List.pairwise_cons.mp sorted
    have gt : ∀ j ∈ children xs, 2*i+1 < j := by
      intro j hj
      have lt := first (j/2) ((children_mem ..).mp hj)
      omega
    change (2*i :: (2*i+1) :: children xs).Pairwise (· < ·)
    simp [List.pairwise_cons, ih more]
    refine ⟨?_, gt⟩
    intro j hj
    have := gt j hj
    omega

theorem level_indices (pairs : List Branch) :
    indices (pairs.flatMap entries) = children (pairs.map Branch.index) := by
  induction pairs with
  | nil => rfl
  | cons a xs ih => simp [indices, entries, children] at *; exact ih

theorem stored (xs : List Node) (pairs : List Branch) (strict : Sorted xs)
    (keys : pairs.map Branch.index = parentKeys xs) :
    Sorted (pairs.flatMap entries) ∧
    ∀ i ∈ indices xs, i ∈ indices (pairs.flatMap entries) ∧
                      i ^^^ 1 ∈ indices (pairs.flatMap entries) := by
  rw [sorted_iff, level_indices, keys]
  refine ⟨children_strict _ (parent_strict _ strict), ?_⟩
  intro i hi
  have mem := (parent_mem xs (i/2)).mpr ⟨i,hi,rfl⟩
  simp [children_mem, Nat.xor_div_two, mem]

variable {M : Type → Type} [Monad M] [LawfulMonad M]

theorem fill_continue {A : Type} (read : M Bytes) (requests : List Request)
    (f g : List Branch → M A)
    (same : ∀ pairs, pairs.map Branch.index =
        requests.map (fun p => p.number/2) → f pairs = g pairs) :
    ((requests.mapM (fill read)) >>= f) = ((requests.mapM (fill read)) >>= g) := by
  induction requests generalizing f g with
  | nil => simpa using same [] rfl
  | cons req rest ih =>
    rw [List.mapM_cons]
    cases h : req.peer with
    | none =>
      simp only [fill, h, bind_assoc, pure_bind]
      apply congrArg (Bind.bind read)
      funext value
      apply ih
      intro pairs eq
      apply same
      simp only [List.map_cons, eq, orderPair]
      split <;> rfl
    | some value =>
      simp only [fill, h, bind_assoc, pure_bind]
      apply ih
      intro pairs eq
      apply same
      simp only [List.map_cons, eq, orderPair]
      split <;> rfl

theorem layer_continue {A : Type} (xs : List Node) (f g : List Node → Program A)
    (same : ∀ ys, indices ys = parentKeys xs → f ys = g ys) :
    (layer xs >>= f) = (layer xs >>= g) := by
  simp only [layer,stream,bind_assoc,pure_bind]
  apply fill_continue
  intro pairs hp
  apply same
  simpa [indices, parentKeys, compress, Function.comp_def] using hp

def climbed (start depth : Nat) (nodes : List Node) : Program (List Node) := do
  let mut current := nodes
  for _ in List.range' start depth do current ← PhysicalChecks.parents current
  return current

def checkedRoot (root : Bytes) : Nat → List Node → Program Bool
  | 0, xs => pure (xs.all (fun a => a.2 == root))
  | d+1, xs => do
    let parents ← layer xs
    checkedRoot root d parents

theorem climb_eq (root : Bytes) (start d : Nat) (xs : List Node) (h : Frontier d xs) :
    checkedRoot root d xs = (do
      let top ← climbed start d xs
      pure (top == [(0,root)])) := by
  induction d generalizing start xs with
  | zero =>
    simp [checkedRoot, climbed, root_guard h]
  | succ d ih =>
    rw [checkedRoot]
    have step : climbed start (d+1) xs = (do
        let ys ← layer xs
        climbed (start+1) d ys) := by
      rw [layer_eq xs h.strict]
      simp only [climbed, List.range'_succ, List.forIn_cons, bind_assoc, pure_bind]
    rw [step, bind_assoc]
    apply layer_continue
    intro ys eq
    exact ih (start+1) ys (next h eq)

end Compact.Portable.MerkleFrontier
