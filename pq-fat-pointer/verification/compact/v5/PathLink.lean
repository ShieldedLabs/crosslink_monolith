module
public import PathVector
public import TypedStatement

/-!
Feed the recovered signer keys and hints to the equation evaluator. Every
selected rank uses one pair, including its exact 561-call row offset.
The evaluator below shares the mathematical plan and field operations
with the protocol. The optimized Rust evaluation is a separate obligation.
-/
@[expose] public section
namespace Compact.Portable.PathLink
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatProtocol FlatProtocol.Algebra PathCount PathReader
set_option maxHeartbeats 400000
set_option maxRecDepth 1050
local infixl:70 " ⊗ " => FlatProtocol.Algebra.mul

theorem ranked {A B : Type} (f : A × Nat → B) (xs : List A) (k : Nat) :
    ((xs.zipIdx k).map f).zipIdx k = (xs.zipIdx k).map fun x => (f x,x.2) := by
  induction xs generalizing k with
  | nil => rfl
  | cons x xs ih => simp [List.zipIdx_cons,ih]

def fromPairs (identity : Bytes) (pairs : List (Bytes × Bytes)) (selector col p : Point) :
    Option (Scalar × Vector Scalar 18) := do
  let rand := eqTable selector
  let e := eqTable p
  let mut weights := Vector.replicate 18 (0 : Nat)
  let mut constant := 0
  for (args,k) in pairs.zipIdx do
    let pl := ((signature identity args.1 args.2).run {}).2
    guard (pl.count == 561)
    let mut seen := Array.replicate 561 (0 : Nat)
    for a in pl.rules do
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

-- The two Source eliminators differ only by their generated names.
-- Rewrite them before comparing the lambdas to avoid expanding the
-- entire signature computation during definitional equality.
set_option linter.auxLemma false in
private theorem sameEliminator.{u} :
    @fromPairs.match_1.{u} = @linkMap.match_1.{u} := rfl

theorem fromPairs_eq (i : Input) (selector col p : Point) :
    fromPairs i.s.vote.identity.val (inputs i) selector col p =
      linkMap i.s i.r (bytes i.hints) selector col p := by
  simp only [fromPairs,inputs,ranked,List.forIn_map,linkMap,PathCount.seats,sameEliminator]

def tables (paths : List PathReader.Path) : Tables :=
  ⟨gateMap,fun s _ _ => fromPairs s.vote.identity.val (paths.map recover)⟩

theorem links (i : Input) :
    (tables (expected i)).links i.s i.r (bytes i.hints) =
      linkMap i.s i.r (bytes i.hints) := by
  funext selector col p
  simp only [tables,recover_expected,fromPairs_eq]

theorem link_eq (i : Input) (g : Shape) :
    link (tables (expected i)) g i.s i.r (bytes i.hints) =
      link Algebra.tables g i.s i.r (bytes i.hints) := by
  simp only [link,links,Algebra.tables]

def check (paths : List PathReader.Path) (s : Statement) (r : Roster s) (hs : Bytes)
    (es : List Event) : Bool :=
  Compact.exhausted ((Algebra.equations (tables paths) (shape s.signers.card) s r hs).run es)

theorem check_eq (i : Input) (es : List Event) :
    check (expected i) i.s i.r (bytes i.hints) es = Compact.equations i.s i.r (bytes i.hints) es := by
  have same (g : Shape) (n : Nat) :
      compression (tables (expected i)) g n = compression Algebra.tables g n := rfl
  simp only [check,Compact.equations,Algebra.equations,same,link_eq]

end Compact.Portable.PathLink
