module
public import RustWide.Types
public import RustField.FunsExternal
@[expose] public section
open Aeneas Aeneas.Std Result
noncomputable section

/-- Array::map threads its mutable closure from left to right. -/
def RustWide.applyAll {T F U : Type}
    (f : core.ops.function.FnMut F T U) : List T → F → Result (List U)
  | [], _ => ok []
  | x::xs, z => do
    let result ← f.call_mut z x
    let ys ← applyAll f xs result.2
    ok (result.1::ys)

@[rust_fun "core::array::{[@T; @N]}::map"]
def core.array.Array.map {T F U : Type} {N : Std.Usize}
    (f : core.ops.function.FnMut F T U) (arr : Std.Array T N) (z : F) :
    Result (Std.Array U N) := do
  let ys ← RustWide.applyAll f arr.val z
  if h : ys.length = N.val then ok (Std.Array.make N ys h)
  else fail .arrayOutOfBounds
