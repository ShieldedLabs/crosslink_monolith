import Quorum.Step

/-! The mathematical facts the quorum and step circuits rest on, stated for proof.

Each `theorem` below ends in `sorry`: the statement is what is to be proven, and no statement is
to change. The `example`s are decided instances that pin a statement's shape; they hold today.

None of these theorems is about the compiled chips. Epoch's Lean framework gives a `BuildM`
program no semantics: a chip is tied to a specification by a checker over its matrices, run when
the circuit is certified (`Proofs/Recovery/Check.lean` upstream). That work is not attempted here,
so the link from these facts to `unrankChip`, `quorum` and `stepChip` rests on the tests in
`tests/quorum.rs`. -/

namespace Crosslink.Quorum.Theorems

/-! ## The digit encoding (`Unrank.lean`)

The chip sums `choose p (m + 1)` over the chains that take a digit, `p` counting the positions
still unassigned before the chain and `m` the picks before it. That sum is the rank of the picked
positions in the combinatorial number system. The chip is sound because the rank determines the
positions. -/

/-- Binomial coefficients by Pascal's rule. -/
def binom : Nat → Nat → Nat
  | _, 0 => 1
  | 0, _ + 1 => 0
  | n + 1, k + 1 => binom n k + binom n (k + 1)

/-- The rank of positions `p₀, p₁, ...`, the first counted as pick number `j`. -/
def rankFrom (j : Nat) : List Nat → Nat
  | [] => 0
  | p :: ps => binom p (j + 1) + rankFrom (j + 1) ps

/-- The rank of increasing positions `p₀ < p₁ < ...`: the sum of `binom pⱼ (j + 1)`. -/
def rank (ps : List Nat) : Nat := rankFrom 0 ps

example : rank [0, 1, 2] = 0 := by decide
example : rank [1, 3, 4] = 8 := by decide
example : rank [2, 3, 4] = 9 ∧ binom 5 3 = 10 := by decide

/-- Increasing positions of one length with one rank are the same positions. -/
theorem rank_injective (ps qs : List Nat) (hp : ps.Pairwise (· < ·)) (hq : qs.Pairwise (· < ·))
    (hlen : ps.length = qs.length) (h : rank ps = rank qs) : ps = qs := by
  sorry

/-- The rank of `k` increasing positions below `n` is below `binom n k`. -/
theorem rank_lt (n : Nat) (ps : List Nat) (hp : ps.Pairwise (· < ·)) (hn : ∀ p ∈ ps, p < n) :
    rank ps < binom n ps.length := by
  sorry

/-- Every value below `binom n k` is the rank of `k` increasing positions below `n`: unranking is
total, so a prover has digits for any digest slice the chip accepts. -/
theorem rank_surjective (n k r : Nat) (hr : r < binom n k) :
    ∃ ps : List Nat, ps.Pairwise (· < ·) ∧ ps.length = k ∧ (∀ p ∈ ps, p < n) ∧ rank ps = r := by
  sorry

/-- Each slice of the digest is narrower than its bucket's count of arrangements, as the
`assert!` in `unrankChip` checks for `choose`: every slice value is a rank. -/
theorem slices_fit :
    2 ^ 57 ≤ binom 64 23 ∧ 2 ^ 35 ≤ binom 41 14 ∧ 2 ^ 24 ≤ binom 27 12 ∧ 2 ^ 12 ≤ binom 15 9 := by
  sorry

/-- The chip's `choose` is the binomial coefficient wherever the chip evaluates it. This one
evaluates a loop in the kernel and may resist; report it if so. -/
theorem choose_eq_binom (p m : Nat) (hp : p ≤ 64) (hm : m ≤ 23) : choose p m = binom p m := by
  sorry

/-! ## Thermometer digits (`Unrank.lean`, `Seat.lean`)

A digit 0 to 4 is four bits, bit `k` (from 1) meaning "the digit is at least `k`". The chip
states `t₂ → t₁`, `t₃ → t₂`, `t₄ → t₃`. A chain's step `s` (0 to 3) hashes when bit `4 - s` is
set, so a chain of digit `d` hashes its last `d` steps, as BLINCS verification does. -/

theorem thermometer_digit (t1 t2 t3 t4 : Bool) (h2 : t2 = true → t1 = true)
    (h3 : t3 = true → t2 = true) (h4 : t4 = true → t3 = true) :
    let d := t1.toNat + t2.toNat + t3.toNat + t4.toNat
    t1 = decide (1 ≤ d) ∧ t2 = decide (2 ≤ d) ∧ t3 = decide (3 ≤ d) ∧ t4 = decide (4 ≤ d) := by
  sorry

/-! ## The stake comparison (`Certificate.lean`, `quorum`)

The circuit adds four 64-bit stakes at 68 bits, twice: all seats (`total`) and the counted seats
(`counted`). It forms `tripled = counted + (counted << 1)` and asks `subNoBorrow` for a 68-bit
`diff` with `diff + ((total << 1) | 1) = tripled` at 69 bits. -/

/-- The equation `subNoBorrow` states, over the adders' outputs. -/
def NoBorrow (s0 s1 s2 s3 c0 c1 c2 c3 : BitVec 64) (diff : BitVec 68) : Prop :=
  let total : BitVec 68 := (s0.setWidth 68 + s1.setWidth 68) + (s2.setWidth 68 + s3.setWidth 68)
  let counted : BitVec 68 := (c0.setWidth 68 + c1.setWidth 68) + (c2.setWidth 68 + c3.setWidth 68)
  let tripled : BitVec 68 := counted + (counted <<< 1)
  diff.setWidth 69 + ((total <<< 1) ||| 1#68).setWidth 69 = tripled.setWidth 69

/-- Soundness: the equation forces a quorum over the natural numbers, with no wrap at any width. -/
theorem quorum_sound (s0 s1 s2 s3 c0 c1 c2 c3 : BitVec 64) (diff : BitVec 68)
    (h : NoBorrow s0 s1 s2 s3 c0 c1 c2 c3 diff) :
    2 * (s0.toNat + s1.toNat + s2.toNat + s3.toNat) <
      3 * (c0.toNat + c1.toNat + c2.toNat + c3.toNat) := by
  sorry

/-- Completeness: every quorum has its `diff`. -/
theorem quorum_complete (s0 s1 s2 s3 c0 c1 c2 c3 : BitVec 64)
    (h : 2 * (s0.toNat + s1.toNat + s2.toNat + s3.toNat) <
      3 * (c0.toNat + c1.toNat + c2.toNat + c3.toNat)) :
    ∃ diff : BitVec 68, NoBorrow s0 s1 s2 s3 c0 c1 c2 c3 diff := by
  sorry

/-! ## The certificate tree (`Step.lean`)

`node` is the hash of two nodes. A tree of height `h` over leaves `t` puts leaf `i` at index `i`;
bit `k` of an index says whether the path's node at level `k` is a right child. -/

section Tree
variable {α : Type} (node : α → α → α)

/-- The root of the complete tree of height `h` over the leaves `t 0, t 1, ...`. -/
def treeRoot : Nat → (Nat → α) → α
  | 0, t => t 0
  | h + 1, t => node (treeRoot h t) (treeRoot h fun i => t (2 ^ h + i))

/-- The root a path gives, as `stepChip` computes it: siblings bottom first, the sibling on the
left when the index bit is set. -/
def pathRoot (leaf : α) (index : Nat) : List α → α
  | [] => leaf
  | sib :: rest =>
    pathRoot (if index % 2 = 1 then node sib leaf else node leaf sib) (index / 2) rest

/-- The siblings of leaf `index` in the tree of height `h` over `t`, bottom first. -/
def siblings : Nat → (Nat → α) → Nat → List α
  | 0, _, _ => []
  | h + 1, t, index =>
    if index < 2 ^ h then siblings h t index ++ [treeRoot node h fun i => t (2 ^ h + i)]
    else siblings h (fun i => t (2 ^ h + i)) (index - 2 ^ h) ++ [treeRoot node h t]

/-- The same leaves with `x` at `index`. -/
def setLeaf (t : Nat → α) (index : Nat) (x : α) : Nat → α := fun i => if i = index then x else t i

/-- Completeness of a step: with the true siblings, any leaf value at `index` leads to the root
of the tree that holds it there. With `x = t index` this is the root before the step. -/
theorem path_root_set (h : Nat) (t : Nat → α) (index : Nat) (x : α) (hi : index < 2 ^ h) :
    pathRoot node x index (siblings node h t index) = treeRoot node h (setLeaf t index x) := by
  sorry

/-- A path that opens to a tree's root is that tree's path, when `node` has no collisions. -/
theorem path_root_binding (inj : ∀ a b c d, node a b = node c d → a = c ∧ b = d)
    (h : Nat) (t : Nat → α) (index : Nat) (leaf : α) (sibs : List α)
    (hlen : sibs.length = h) (hi : index < 2 ^ h)
    (open_ : pathRoot node leaf index sibs = treeRoot node h t) :
    leaf = t index ∧ sibs = siblings node h t index := by
  sorry

/-- Statement (d) of the step circuit: when `node` has no collisions, siblings that lead from
`zero` at `index` to a tree's root show that leaf empty, and with `leaf` lead to the root of the
same tree with `leaf` written there and nothing else changed. -/
theorem append_sound (inj : ∀ a b c d, node a b = node c d → a = c ∧ b = d)
    (h : Nat) (t : Nat → α) (index : Nat) (zero leaf : α) (sibs : List α)
    (hlen : sibs.length = h) (hi : index < 2 ^ h)
    (before : pathRoot node zero index sibs = treeRoot node h t) :
    t index = zero ∧ pathRoot node leaf index sibs = treeRoot node h (setLeaf t index leaf) := by
  sorry

end Tree

/-- A tree of height 3 over the leaves 1, 2, 4, 8, ..., with a pairing that has no collisions on
small numbers. Leaf 5 is rewritten. -/
example :
    let node := fun a b : Nat => (a + b) * (a + b + 1) / 2 + b
    let t := fun i : Nat => 2 ^ i
    pathRoot node (t 5) 5 (siblings node 3 t 5) = treeRoot node 3 t ∧
      pathRoot node 7 5 (siblings node 3 t 5) = treeRoot node 3 (setLeaf t 5 7) ∧
      pathRoot node 7 5 (siblings node 3 t 5) ≠ treeRoot node 3 t := by
  decide

end Crosslink.Quorum.Theorems
