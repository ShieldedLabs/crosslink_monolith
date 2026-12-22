module

public import SignatureSpec

/-!
Functional correctness of honest authentication paths for the binary trees
used by both FORS and the hypertree. No hypothesis on the hash function.
-/

@[expose] public section
namespace SignatureSpec.Signing

/-- A tree is specified by its whole leaf layer and its address at each
    internal node. The address receives the zero-based path step. -/
structure Tree (h : Nat) where
  p : Bytes 32
  leaf : Fin (2 ^ h) → Node
  address : (k : Fin h) → Fin (2 ^ (h - (k.val + 1))) → Address

namespace Tree
variable {h : Nat}

def child (k : Fin h) (parent : Fin (2 ^ (h - (k.val + 1)))) (right : Bool) :
    Fin (2 ^ (h - k.val)) :=
  ⟨2 * parent.val + (if right then 1 else 0), by
    rw [show h - k.val = h - (k.val + 1) + 1 by omega, Nat.pow_succ]
    split <;> omega⟩

/-- Construct each node bottom-up from its genuine, ordered children. -/
def level (t : Tree h) : (n : Nat) → n ≤ h → Fin (2 ^ (h - n)) → Node
  | 0, _, i => t.leaf i
  | n + 1, hn, i =>
    let k : Fin h := ⟨n, hn⟩
    let left := level t n (by omega) (child k i false)
    let right := level t n (by omega) (child k i true)
    nodeHash t.p (t.address k i) (join left right) (by decide)

def root (t : Tree h) : Node := t.level h le_rfl ⟨0, Nat.two_pow_pos _⟩

/-- The transmitted sibling is the other child of the same parent. -/
def sibling (t : Tree h) (index : Fin (2 ^ h)) (k : Fin h) : Node :=
  t.level k.val (by omega) (child k (parentIndex index k) (!index.val.testBit k.val))

private def along (index : Fin (2 ^ h)) (n : Fin (h + 1)) : Fin (2 ^ (h - n.val)) :=
  ⟨index.val / 2 ^ n.val, by
    rw [Nat.div_lt_iff_lt_mul (Nat.two_pow_pos _), Nat.pow_sub_mul_pow 2 (by omega)]
    exact index.isLt⟩

private def current (t : Tree h) (index : Fin (2 ^ h)) (n : Fin (h + 1)) : Node :=
  t.level n.val (by omega) (along index n)

private theorem current_zero (t : Tree h) (i : Fin (2 ^ h)) :
    t.current i 0 = t.leaf i := by
  change t.leaf (along i 0) = _
  exact congrArg t.leaf (Fin.ext (Nat.div_one _))

private theorem current_last (t : Tree h) (i : Fin (2 ^ h)) :
    t.current i (Fin.last h) = t.root := by
  change t.level h le_rfl (along i (Fin.last h)) = _
  exact congrArg (t.level h le_rfl) (Fin.ext (Nat.div_eq_of_lt i.isLt))

private theorem one_step (t : Tree h) (i : Fin (2 ^ h)) (k : Fin h) :
    let y := t.current i k.castSucc
    let other := t.sibling i k
    let pair := if i.val.testBit k.val then join other y else join y other
    nodeHash t.p (t.address k (parentIndex i k)) pair (by decide) = t.current i k.succ := by
  have branch : along i k.castSucc = child k (parentIndex i k) (i.val.testBit k.val) :=
    Fin.ext (parent_split i k)
  simp only [current, sibling, branch, Fin.val_succ]
  rw [level]
  cases i.val.testBit k.val <;> rfl

private theorem fold_levels {α : Type} (state : Fin (h + 1) → α)
    (advance : α → Fin h → α)
    (step : ∀ k, advance (state k.castSucc) k = state k.succ) :
    (List.finRange h).foldl advance (state 0) = state (Fin.last h) := by
  induction h with
  | zero => rfl
  | succ n ih =>
    rw [List.finRange_succ, List.foldl_cons, List.foldl_map]
    have base : advance (state 0) 0 = state (Fin.succ (0 : Fin (n + 1))) := step 0
    rw [base]
    exact ih (fun i => state i.succ) (fun x k => advance x k.succ) (fun k => step k.succ)

/-- Applying the existing verifier's path function to any selected leaf
    and its genuine siblings recovers the root of the entire tree. -/
theorem path_root (t : Tree h) (i : Fin (2 ^ h)) :
    path t.p i t.address (t.sibling i) (t.leaf i) = t.root := by
  rw [← current_zero, ← current_last]
  exact fold_levels (t.current i) _ (one_step t i)

end Tree
end SignatureSpec.Signing
