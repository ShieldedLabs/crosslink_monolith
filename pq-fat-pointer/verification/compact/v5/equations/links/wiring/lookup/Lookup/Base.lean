module
public import Eval.Schedule
@[expose] public section
namespace RustEval.Lookup
open FlatProtocol FlatProtocol.Algebra FlatSpec ScalarBridge FatPointer Wiring
open scoped FlatTranspose
noncomputable section
set_option maxHeartbeats 500000
set_option maxRecDepth 2000

abbrev Values := Vector Nat 18
abbrev Frame := Values × Nat × Array Nat
abbrev Totals := Values × Nat

def rule (rand : Array Nat) (col : Point) (e : Array Nat) (k : Nat)
    (a : Assignment) (s : Frame) : Option (ForInStep Frame) := do
  let bitsSeen ← s.2.2[a.call]?
  _root_.guard (!bitsSeen.testBit a.col)
  let seen := s.2.2.setIfInBounds a.call (bitsSeen + 2^a.col)
  let j ← colIx a.col
  let row := 561*k+a.call
  let w := mul (← rand[row]?) (← col[a.col]?)
  let weights := s.1.set j (s.1.get j ^^^ mul w (← e[row]?))
  match a.src with
  | .literal x => return .yield (weights,s.2.1 ^^^ mul w x,seen)
  | .output prev limb =>
    let out ← colIx (14+limb)
    let ws := weights.set out (weights.get out ^^^ mul w (← e[561*k+prev]?))
    return .yield (ws,s.2.1,seen)

def chunk (rand : Array Nat) (col : Point) (e : Array Nat) (a : Plan × Nat)
    (s : Totals) : Option (ForInStep Totals) := do
  _root_.guard (a.1.count == 561)
  let q ← forIn a.1.rules (s.1,s.2,Array.replicate 561 0) (rule rand col e a.2)
  return .yield (q.1,q.2.1)

def foldPlans (rand : Array Nat) (col : Point) (e : Array Nat) (ps : List (Plan × Nat)) :
    Option (Nat × Values) := do
  let q ← forIn ps (Vector.replicate 18 0,0) (chunk rand col e)
  return (q.2,q.1)

def selected (s : Statement) (r : Roster s) (hints : Bytes) : List (Plan × Nat) :=
  ((List.finRange s.seats.val).filter fun i => s.selected i.val).zipIdx.map
    (fun a => (((signature s.vote.identity.val (r a.1).key.val
       ((hints.drop (80*a.2)).take 80)).run {}).2,a.2))

def assignment : RustEval.Word → Assignment
  | .fix i j v => ⟨i.val,j.val,.literal (scalar v)⟩
  | .copy i j src k => ⟨i.val,j.val,.output src.val k.val⟩

theorem set_bit (x j k : Nat) (h : x.testBit j = false) :
    (x + 2^j).testBit k = (decide (k = j) || x.testBit k) := by
  rcases lt_trichotomy k j with l | eq | g
  · rw [Nat.add_comm,Nat.testBit_two_pow_add_gt l]
    simp [l.ne]
  · subst k
    rw [Nat.add_comm,Nat.testBit_two_pow_add_eq,h]; simp
  · let m := x % 2^(j+1)
    have hm : m < 2^(j+1) := Nat.mod_lt x (Nat.two_pow_pos _)
    have small : m < 2^j := by
      by_contra! hl
      have yes := Nat.testBit_of_two_pow_le_and_two_pow_add_one_gt hl hm
      simp [m,h] at yes
    have lt : m+2^j < 2^(j+1) := by rw [pow_succ]; omega
    have dec : x = 2^(j+1)*(x / 2^(j+1)) + m := (Nat.div_add_mod x _).symm
    rw [dec,Nat.add_assoc,Nat.testBit_two_pow_mul_add _ lt,Nat.testBit_two_pow_mul_add _ hm]
    simp [g.ne', show ¬ k < j+1 by omega]

end
end RustEval.Lookup
