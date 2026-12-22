module
public import PhysicalChecks

/-! Two presentations of an opening level. The indexed reference scans
    every known node. A streaming implementation consumes the next node
    immediately when it is the sibling of the current one. -/
@[expose] public section
namespace Compact.Portable.MerkleFrontier
open FlatSpec

set_option maxHeartbeats 900000

abbrev Node := Nat × Bytes

/-- Exactly one request per active parent. none needs an external digest. -/
structure Request where
  number : Nat
  value : Bytes
  peer : Option Bytes

def choose (i : Nat) (x : Bytes) (next : Option Node) : Request :=
  ⟨i, x, match next with
    | some (j,y) => if j == i ^^^ 1 then some y else none
    | none => none⟩

/-- Use the next element as a peekable iterator does. There is no
    external sibling read between a known left and right child. -/
def scan : List Node → List Request
  | [] => []
  | [(i,x)] => [⟨i,x,none⟩]
  | (i,x) :: (j,y) :: rest =>
    if j == i ^^^ 1 then
      ⟨i,x,some y⟩ :: scan rest
    else
      ⟨i,x,none⟩ :: scan ((j,y) :: rest)

/-- The loop control used by FlatProtocol.parents. -/
def indexed (all : List Node) : List (Node × Nat) → Option Nat → List Request
  | [], _ => []
  | ((i,x),j) :: rest, prev =>
    if prev == some (i/2) then indexed all rest prev
    else choose i x all[j+1]? :: indexed all rest (some (i/2))

def Sorted (xs : List Node) : Prop :=
  xs.Pairwise (fun a b => a.1 < b.1)

theorem peer (i : Nat) : i ^^^ 1 = if i%2 = 0 then i+1 else i-1 := by
  have half : (i ^^^ 1)/2 = i/2 := by rw [Nat.xor_div_two]; simp
  have low := Nat.xor_mod_two_eq_one (a := i) (b := 1)
  split <;> omega

theorem paired {i j : Nat} (lt : i < j) :
    j = i ^^^ 1 ↔ i/2 = j/2 := by
  rw [peer]
  split <;> omega

private theorem next_pos (all : List Node) (j : Nat) (n : Node) (rest : List Node)
    (suffix : all.drop j = n :: rest) : all[j+1]? = rest.head? := by
  have h := congrArg (fun xs => xs[1]?) suffix
  simpa [List.getElem?_drop, List.head?_eq_getElem?] using h

private theorem shifted (all : List Node) (j : Nat) (n : Node) (rest : List Node)
    (suffix : all.drop j = n :: rest) : all.drop (j+1) = rest := by
  rw [← List.drop_drop, suffix]
  rfl

/-- Enough information to resume after any number of complete parents. -/
theorem indexed_scan (all rest : List Node) (j : Nat) (prev : Option Nat)
    (suffix : all.drop j = rest) (order : Sorted rest)
    (fresh : ∀ a ∈ rest, prev ≠ some (a.1/2)) :
    indexed all (rest.zipIdx j) prev = scan rest := by
  match rest with
  | [] => simp [indexed, scan]
  | [(i,x)] =>
    have ok : prev ≠ some (i/2) := fresh (i,x) (by simp)
    simp [indexed, scan, choose, ok, next_pos _ _ _ _ suffix]
  | (i,x) :: (k,y) :: tail =>
    have ord := List.pairwise_cons.mp order
    have lt : i < k := ord.1 _ (List.mem_cons_self ..)
    have after := List.pairwise_cons.mp ord.2
    have ok : prev ≠ some (i/2) := fresh (i,x) (by simp)
    have next := shifted _ _ _ _ suffix
    have peek := next_pos _ _ _ _ suffix
    by_cases eq : k = i ^^^ 1
    · have same := (paired lt).mp eq
      have far : ∀ a ∈ tail, some (i/2) ≠ some (a.1/2) := by
        intro a ha
        have h : k < a.1 := after.1 a ha
        simp only [ne_eq, Option.some.injEq]
        omega
      have ih := indexed_scan all tail (j+1+1) (some (i/2))
        (shifted _ _ _ _ next) after.2 far
      rw [List.zipIdx_cons, indexed, ite_eq_right (by simpa using ok),
        List.zipIdx_cons, indexed, ite_eq_left (by simp [same]), ih, scan,
        ite_eq_left (by simp [eq])]
      simp [choose, peek, eq]
    · have diff := mt (paired lt).mpr eq
      have far : ∀ a ∈ (k,y) :: tail, some (i/2) ≠ some (a.1/2) := by
        intro a ha
        have ge : k ≤ a.1 := by
          rcases List.mem_cons.mp ha with rfl | h
          · exact Nat.le_refl _
          · exact Nat.le_of_lt (after.1 _ h)
        simp only [ne_eq, Option.some.injEq]
        omega
      have ih := indexed_scan all ((k,y) :: tail) (j+1) (some (i/2)) next ord.2 far
      rw [List.zipIdx_cons, indexed, ite_eq_right (by simpa using ok), ih, scan,
        ite_eq_right (by simpa using eq)]
      simp [choose, peek, eq]
termination_by rest.length
decreasing_by all_goals simp

theorem indexed_exact (nodes : List Node) (order : Sorted nodes) :
    indexed nodes nodes.zipIdx none = scan nodes :=
  indexed_scan nodes nodes 0 none (by simp) order (by simp)

end Compact.Portable.MerkleFrontier
