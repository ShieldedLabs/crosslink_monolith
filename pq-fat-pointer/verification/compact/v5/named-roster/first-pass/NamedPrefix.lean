module
public import ReleaseSuffix
public import NamedMessage

/-! The independent named-roster equation reduction uses the historical
    hash-call plan with its message input replaced by the finalizer name.
    The arithmetic worker still has to establish correspondence to it. -/
@[expose] public section
namespace NamedRoster.Prefix
open HistoricalProtocol FlatSpec HistoricalProtocol.Algebra
open Aeneas Aeneas.Std WP
open HistoricalCompact.Portable
open Compact.Portable
local infixl:70 " ⊗ " => HistoricalProtocol.Algebra.mul

def packWords (words : List Nat) : Bytes :=
  words.flatMap (littleEndian 8)

def inputAssignments (input : Bytes) (column : Nat) : List Assignment :=
  [3, 2, 1, 0].map (fun i => ⟨0, column+i, .literal (low 8 (input.drop (8*i)))⟩)

def messagePlan (identity finalizer : Bytes) : Plan :=
  ⟨1, inputAssignments finalizer 4 ++
    [⟨0, 13, .literal (32 + 27*2^32)⟩, ⟨0, 12, .literal 0⟩] ++
    [11, 10, 9, 8].map (fun i => ⟨0, i, .literal 0⟩) ++ inputAssignments identity 0⟩

def replaceFirst (plan : Plan) (identity finalizer : Bytes) : Plan :=
  ⟨plan.count, plan.rules.filter (fun a => a.call != 0) ++
    (messagePlan identity finalizer).rules⟩

def signerPlan (identity key finalizer hints : Bytes) : Plan :=
  replaceFirst ((signature identity key hints).run {}).2 identity finalizer

theorem unchanged_count (plan : Plan) (identity finalizer : Bytes) :
    (replaceFirst plan identity finalizer).count = plan.count := rfl

private theorem message_row (identity finalizer : Bytes) :
    ∀ a ∈ (messagePlan identity finalizer).rules, a.call = 0 := by
  intro a inside
  have rows : (messagePlan identity finalizer).rules.map Assignment.call =
      List.replicate 14 0 := rfl
  have seen := List.mem_map_of_mem (f := Assignment.call) inside
  rw [rows] at seen
  simpa using seen


theorem later_rules (plan : Plan) (identity finalizer : Bytes) :
    (replaceFirst plan identity finalizer).rules.filter (fun a => a.call != 0) =
      plan.rules.filter (fun a => a.call != 0) := by
  unfold replaceFirst
  rw [List.filter_append, List.filter_filter]
  simp only [Bool.and_self]
  have noLater : (messagePlan identity finalizer).rules.filter (fun a => a.call != 0) = [] := by
    apply List.filter_eq_nil_iff.mpr
    intro a inside
    simp [message_row identity finalizer a inside]
  rw [noLater, List.append_nil]

def fromPath (identity : Bytes) (path : Compact.Portable.PathReader.Path) : Option Plan := do
  let finalizer ← path.finalizer
  guard (finalizer.length == 4)
  let hints := packWords (path.digest ++ path.messages.flatten)
  return signerPlan identity (packWords path.key) (packWords finalizer) hints

def evaluate (plans : List Plan) (selector col p : Point) : Option (Scalar × Vector Scalar 18) := do
  let rand := eqTable selector
  let e := eqTable p
  let mut weights := Vector.replicate 18 (0 : Nat)
  let mut constant := 0
  for (plan,k) in plans.zipIdx do
    guard (plan.count == 561)
    let mut seen := Array.replicate 561 (0 : Nat)
    for a in plan.rules do
      let bitsSeen ← seen[a.call]?
      guard (!bitsSeen.testBit a.col)
      seen := seen.setIfInBounds a.call (bitsSeen + 2^a.col)
      let j ← colIx a.col
      let row := 561*k+a.call
      let w := (← rand[row]?) ⊗ (← col[a.col]?)
      weights := weights.set j (weights.get j ^^^ (w ⊗ (← e[row]?)))
      match a.src with
      | .literal x => constant := constant ^^^ (w ⊗ x)
      | .output prev limb =>
        let out ← colIx (14+limb)
        weights := weights.set out (weights.get out ^^^ (w ⊗ (← e[561*k+prev]?)))
  return (constant, weights)

/-- Same communication schedule as the flat link check. The coefficient
    evaluator uses the release's selected name in each first hash row. -/
def links (g : Shape) (plans : List Plan) : Read (List (Point × Scalar)) := do
  let selector ← many g.logCalls sample
  let col ← many 18 sample
  let rs ← layer g.logCalls
  let p := (rs.map Round.t).reverse
  let (constant, weights) ← liftM (evaluate plans selector col p)
  let last ← many 32 value
  guard (fold rs constant == dot weights.toList (last.take 18))
  let q ← many 5 sample
  let values ← many g.groups value
  guard (mle values (p.drop g.blockLog) == mle last q)
  let base := q ++ [0] ++ p.take g.blockLog
  return values.zipIdx.map fun (v,i) => (base ++ bits g.highLog i,v)

def reduction (input : Solver.Input) : Read (Scalar × Weight) := do
  let g := shape input.paths.length
  Algebra.root
  let z ← many g.mu sample
  let ood ← value
  let (q, raw) ← compression Algebra.tables g (561 * input.paths.length)
  let (p, slices) ← pack g q raw
  let plans ← liftM (input.paths.mapM (fromPath (packWords input.key)))
  let claims ← links g plans
  let random ← many 16 sample
  let alpha ← sample
  return ring p slices random alpha (claims ++ [(z, ood)])

def reference : ReleaseSuffix.Prefix :=
  fun input events => (reduction input).run events

theorem verify_for (native : RustExit.Reduce) (law : ReleaseSuffix.Reduction native reference)
    (expected : Slice Aeneas.Std.U8) (pin : Bool)
    (st packet : Slice Aeneas.Std.U8) :
    @RustEntry.v5.verify_for (ReleaseSuffix.pass native) expected pin st packet
      ⦃ out =>
        out = Driver.verifyFor (NativeSolverEntry.reference (ReleaseSuffix.equations reference))
          5 1 [1,1,0,0] (RustPilot.bytes expected) pin (RustPilot.bytes st) (RustPilot.bytes packet) ⦄ :=
  ReleaseSuffix.verify_for native reference law expected pin st packet

end NamedRoster.Prefix
