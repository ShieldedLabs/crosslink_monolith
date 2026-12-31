module
public import GkrWiring.Run
public import FlatTranspose.Packed
public import FlatTranspose.Blocks
/-! Convert the six physical accumulator words in order and pass them to
    the translated reducer for the selected arithmetic backend. -/
@[expose] public section
namespace RustGkrControl.Machine
open Aeneas Aeneas.Std Result ScalarBridge FlatTranspose
open Finset
noncomputable section
set_option maxHeartbeats 1550000

inductive Backend
| x86
| apple

def wide : Backend → E → E → Result Words
  | .x86 => xwide
  | .apple => awide

def join : Words → Result (Array (Array U64 2#usize) 3#usize)
  | [a,b,c,d,e,f] => ok (Array.make 3#usize [
      Array.make 2#usize [a,b],Array.make 2#usize [c,d],Array.make 2#usize [e,f]])
  | _ => fail .arrayOutOfBounds

theorem join_ok (u : Deferred.Acc) : join (flat u) = ok (RustMixed.coeffs u) := by
  rw [flat,Deferred.coefficients_flatten]
  rfl

def reduce (cpu : Backend) (ws : Words) : Result E := do
  let coeffs ← join ws
  match cpu with
  | .x86 =>
    let x ← RustXmm.field.gf2_64x3.F192Unreduced.reduce ⟨coeffs⟩
    ok (RustXmm.toE x)
  | .apple =>
    let x ← RustArm.reduce ⟨coeffs⟩
    ok (RustArm.toE x)

def block (cpu : Backend) (coeff slices : Nat → E) (b : Nat) : Result E := do
  let ws ← blockLoop (wide cpu) (fun j => coeff (64*b+j)) slices 64
  reduce cpu ws

theorem block_ok (cpu : Backend) (coeff slices : Nat → E) (b : Nat) :
    block cpu coeff slices b = ok (∑ j ∈ range 64, coeff (64*b+j) * slices j) := by
  cases cpu with
  | x86 =>
    obtain ⟨u,w,h⟩ := x86_block coeff slices b
    simp only [block,wide,w,bind_ok,reduce,join_ok,h]
    rfl
  | apple =>
    obtain ⟨u,w,h⟩ := apple_block coeff slices b
    simp only [block,wide,w,bind_ok,reduce,join_ok,h]
    rfl

def multiply (cpu : Backend) (x y : E) : Result E := do
  match cpu with
  | .x86 =>
    let z ← RustXmm.mul (RustMixed.toX x) (RustMixed.toX y)
    ok (RustXmm.toE z)
  | .apple =>
    let z ← RustNeon.mul (toN x) (toN y)
    ok (RustNeon.toE z)

theorem multiply_ok (cpu : Backend) (x y : E) : multiply cpu x y = ok (x*y) := by
  cases cpu <;> simp only [multiply,xmul,nmul,bind_ok] <;> rfl

def accumulate (x y : E) : Result E := do
  let z ← RustWide.add (RustWide.ofE x) (RustWide.ofE y)
  ok (RustWide.toE z)

theorem accumulate_ok (x y : E) : accumulate x y = ok (x+y) := by
  simp only [accumulate,RustWide.add_ok,RustGkrLayer.canonical,bind_ok]
  rfl

end
end RustGkrControl.Machine
