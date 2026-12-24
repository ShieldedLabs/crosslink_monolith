module
public import Legacy.FlatProtocol

/-! Upper bound for a normalized named-roster child with every
    query occurrence serialized separately, before sharing siblings. -/
@[expose] public section
namespace NamedRoster.Recursion.Capacity
open HistoricalProtocol
set_option maxRecDepth 12000

def childBudget (seats signers : Nat) : Nat :=
  12 + 88 * seats + 80 * signers + frontBytes (shape signers) + maxPathBytes (shape signers)



theorem budget_monotone (seats extra signers : Nat) :
    childBudget seats signers ≤ childBudget (seats+extra) signers := by
  unfold childBudget
  omega

theorem bound {seats signers : Nat} (hs : seats ≤ 1024) (one : 1 ≤ signers) (all : signers ≤ seats) :
    childBudget seats signers ≤ 569980 := by
  have finite : ∀ n : Fin 1024, childBudget 1024 (n.val+1) ≤ 569980 := by
    decide +kernel
  have result := finite ⟨signers-1,by omega⟩
  change childBudget 1024 (signers-1+1) ≤ 569980 at result
  rw [Nat.sub_add_cancel one] at result
  have upper := budget_monotone seats (1024-seats) signers
  rw [Nat.add_sub_of_le hs] at upper
  exact upper.trans result

/-- Positive byte charges in the full child's normalized transcript
    controller. Challenge draws, including the cache, charge no bytes. -/
inductive Charge
  | digest : Charge
  | scalar : Nat → Charge
  | openings : Nat → Nat → Nat → Charge

def Charge.bytes : Charge → Nat
  | .digest => 32
  | .scalar n => 24*n
  | .openings count words depth => count*(8*words+32*depth)

def charge (xs : List Charge) : Nat := (xs.map Charge.bytes).sum

/-- The branches of the compression, packing and link readers emit this
    positive-byte schedule. Each reduction round reads exactly two scalars. -/
def prefixCharges (g : Shape) : List Charge :=
  [.digest, .scalar 1, .scalar (3*g.logCalls), .scalar 28, .scalar 3,
   .scalar 2, .scalar 16, .scalar 64, .scalar (2*g.highLog), .scalar 64,
   .scalar (2*g.logCalls), .scalar 32, .scalar g.groups]

def whir (v : Level) : List Charge :=
  [.scalar (2*v.folds)] ++
    (if v.final then [.scalar (2^v.remaining)] else [.digest,.scalar 1]) ++
    [.scalar 1, .openings v.count v.words v.depth] ++
    (if v.final then [.scalar (2*v.remaining)] else [])

private theorem charge_front (g : Shape) :
    charge (prefixCharges g) = 32 + 24 * (1 + 3*g.logCalls + 28 + 3 + 2 + 16 +
      64 + 2*g.highLog + 64 + 2*g.logCalls + 32 + g.groups) := by
  simp [charge,prefixCharges,Charge.bytes]
  omega

private theorem charge_levels (xs : List Level) :
    charge (xs.flatMap whir) =
      (xs.map fun v => 48*v.folds + 24 +
        if v.final then 24*2^v.remaining + 48*v.remaining else 32 + 24).sum +
      (xs.map fun v => v.count * (8*v.words + 32*v.depth)).sum := by
  induction xs with
  | nil => rfl
  | cons v vs ih =>
    have split : charge (whir v ++ vs.flatMap whir) =
        charge (whir v) + charge (vs.flatMap whir) := by simp [charge]
    rw [List.flatMap_cons,split,ih]
    cases flag : v.final <;> simp [charge,whir,Charge.bytes,flag] <;> omega

theorem tape_budget (g : Shape) :
    charge (prefixCharges g ++ (levels g).flatMap whir) =
      frontBytes g + maxPathBytes g := by
  have split : charge (prefixCharges g ++ (levels g).flatMap whir) =
      charge (prefixCharges g) + charge ((levels g).flatMap whir) := by simp [charge]
  rw [split,charge_front,charge_levels]
  unfold frontBytes maxPathBytes
  simp [Nat.add_assoc]

theorem cap (seats signers : Nat) (hs : seats ≤ 1024) (one : 1 ≤ signers)
    (all : signers ≤ seats) :
    12 + 88*seats + 80*signers + charge (prefixCharges (shape signers) ++ (levels (shape signers)).flatMap whir) ≤
      1048576 := by
  rw [tape_budget]
  have upper := bound hs one all
  unfold childBudget at upper
  omega

end NamedRoster.Recursion.Capacity
