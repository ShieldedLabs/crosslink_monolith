module
public import RustInstance.Types
public import NativeCaller

/-!
Explicit external definitions for the constructor projection. Diagnostics are
erased only within an ordinary Rust error. Aeneas failure and divergence are
retained by every binding operation. The application identity digest uses the
mathematical derive-key operation, separate from the proof transcript.
-/
@[expose] public section
namespace RustInstance
open Aeneas Aeneas.Std Result RustPilot Compact.Portable

def core.ops.range.RangeInclusive.contains
    (_ _ _ : core.cmp.PartialOrd U16 U16) (r : core.ops.range.RangeInclusive U16) (x : U16) :
    Result Bool :=
  ok (decide (r.exhausted = false ∧ r.start.val ≤ x.val ∧ x.val ≤ r.«end».val))

abbrev core.option.Option.ok_or_else {T E F : Type} := @RustWalk.core.option.Option.ok_or_else T E F
abbrev core.result.Result.ok {T E : Type} := @RustWalk.core.result.Result.ok T E

def core.option.Option.Insts.CoreOpsTry_traitTry.branch {T : Type} (x : Option T) :
    Result (core.ops.control_flow.ControlFlow (Option Never) T) :=
  match x with
  | some a => ok (.Continue a)
  | none => ok (.Break none)

def core.option.Option.Insts.CoreOpsTry_traitFromResidualOptionNever.from_residual
    (T : Type) (r : Option Never) : Result (Option T) :=
  match r with
  | none => ok none
  | some n => nomatch n

def iterAny {T F : Type} (f : core.ops.function.FnMut F T Bool) (s : Slice T) (i : Nat) (g : F) :
    List T → Result (Bool × core.slice.iter.Iter T)
  | [] => ok (false,⟨s,i⟩)
  | x :: xs => do
    let (stop, g') ← f.call_mut g x
    if stop then ok (true,⟨s,i+1⟩) else iterAny f s (i+1) g' xs

def core.slice.iter.Iter.Insts.CoreIterTraitsIteratorIteratorSharedAT.any
    {T F : Type} (f : core.ops.function.FnMut F T Bool) (it : core.slice.iter.Iter T) (g : F) :
    Result (Bool × core.slice.iter.Iter T) :=
  iterAny f it.slice it.i g (it.slice.val.drop it.i)

def typed.Error.msg : Result typed.Message := ok ()
def typed.Message.Insts.CoreOpsFunctionFnOnceTupleSharedAStrError.call_once
    (_ : typed.Message) (_ : Str) : Result typed.Error := ok ()
abbrev typed.statement_hash := RustRoster.statement_hash

def statement.derive (ctx : Str) (parts : Slice (Slice U8)) : Result (Array U8 32#usize) :=
  ok (asRoot ⟨ApplicationHash.derive (bytes ctx) (parts.val.flatMap bytes),
    ApplicationHash.derive_length ..⟩)

def decodeFields (f : RustDecode.Fields) : v5.decode.Fields :=
  ⟨f.«namespace», f.tfc_hash, f.height, f.round, f.seats, f.bitmap, f.roster⟩

def v5.decode.statement (raw : Slice U8) : Result (Option v5.decode.Fields) := do
  let f ← RustDecode.statement raw
  ok (f.map decodeFields)

def v5.paths.ROW : Result Usize := ok RustPaths.ROW
def v5.paths.HINT : Result Usize := ok RustPaths.HINT

def pathError : RustPaths.Error → v5.paths.InputPathError
  | .Roster => .Roster
  | .PartialHint => .PartialHint
  | .MissingHint => .MissingHint
  | .HintCount => .HintCount

def v5.paths.read_vec (seats : Usize) (bitmap : Array U32 32#usize)
    (rows hints : Slice U8) : Result (core.result.Result (alloc.vec.Vec v5.paths.Path) v5.paths.InputPathError) := do
  let r ← RustPaths.read_vec seats bitmap rows hints
  match r with
  | .Ok v => ok (.Ok v)
  | .Err e => ok (.Err (pathError e))

end RustInstance
