module
public import Quorum.Types

/-! Interpret the extracted gate sequence as a checked assignment.
    Addition and multiplication are used on bit wires only. A failed
    equality represents an unsatisfied gate in the emitted circuit. -/
@[expose] public section
namespace RustFullQuorum
open Aeneas Aeneas.Std Result

def core.option.Option.unwrap_or_else {T F : Type _} (f : core.ops.function.FnOnce F Unit T)
    (o : Option T) (env : F) : Result T :=
  match o with | none => f.call_once env () | some x => ok x

def core.option.OptionShared0T.copied {T : Type _} (_ : core.marker.Copy T)
    (o : Option T) : Result (Option T) := ok o

def ops.W.Insts.CoreCloneClone.clone : ops.W → Result ops.W := ok
def ops.Context.selected (ctx : ops.Context) (i : U16) : Result Bool := ok (ctx i.val)
def ops.Builder.zero (_ : ops.Builder) : Result ops.W := ok 0
def ops.Builder.one (_ : ops.Builder) : Result ops.W := ok 1

def parts (n x : Nat) : List Bool := (List.range n).map fun i => x.testBit i

def ops.W.bits (n : Usize) (x : ops.W) : Result (Array ops.W n) :=
  if x < 2^n.val then
    ok (Array.from ((parts n.val x).map Bool.toNat) (by simp [parts]))
  else fail .panic

def ops.W.is_zero (w : ops.W) : Result Unit := if w = 0 then ok () else fail .panic
def ops.W.equal (x y : ops.W) : Result Unit := if x = y then ok () else fail .panic
def ops.W.nonzero (w : ops.W) : Result Unit := if w ≠ 0 then ok () else fail .panic
def ops.W.Insts.CoreOpsArithAddWW.add (x y : ops.W) : Result ops.W := ok (x ^^^ y)
def ops.W.Insts.CoreOpsArithMulWW.mul (x y : ops.W) : Result ops.W := ok (x*y)

end RustFullQuorum
