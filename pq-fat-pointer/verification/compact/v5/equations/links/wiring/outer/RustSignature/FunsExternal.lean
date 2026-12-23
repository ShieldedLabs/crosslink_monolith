module
public import RustSignature.Types
public import WordDigits.Digits
@[expose] public section
namespace RustSignature
open Aeneas Aeneas.Std Result
noncomputable section

def Builder.quad {W : Type _} (ops : Wiring W) (b : Builder W)
    (v : Slice (Option Usize)) (base : U64) (shift : U32) :
    Result (Usize × Builder W × Slice (Option Usize)) := do
  let (i,t,out) ← QuadStep.root ⟨ops.zero_suffix,ops.fix_key,ops.fix,ops.copy⟩
    ⟨b.sink,b.key,b.next⟩ v base shift
  ok (i,⟨t.sink,t.key,t.next⟩,out)

def Builder.chains {W : Type _} (ops : Wiring W) (b : Builder W)
    (digits : Array U8 64#usize) (base : U64) : Result (Array (Option Usize) 64#usize × Builder W) := do
  let (v,t) ← ChainStep.root ⟨ops.zero_suffix,ops.fix_key,ops.fix,ops.copy⟩
    ⟨b.sink,b.key,b.next⟩ digits base
  ok (v,⟨t.sink,t.key,t.next⟩)

def crosslink_lean.digits := WordDigits.digits
end
end RustSignature
