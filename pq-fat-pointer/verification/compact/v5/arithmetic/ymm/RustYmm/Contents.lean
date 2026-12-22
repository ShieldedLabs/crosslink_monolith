module
public import RustYmm.Funs
@[expose] public section
namespace RustYmm
open Aeneas Aeneas.Std Result ScalarBridge
open _root_.core.core_arch.x86
open field.gf2_64x3 field.gf2_64x3.x86_64
set_option linter.internalConstructors false
noncomputable section

def tableArray (bs : List U8) (h : bs.length = 32) : Std.Array U8 32#usize :=
  Std.Array.make 32#usize bs h

def output (n : BitVec 8) : U8 :=
  let s := n ^^^ (n >>> 1) ^^^ (n >>> 3)
  ⟨s ^^^ (s <<< 1) ^^^ (s <<< 3) ^^^ (s <<< 4)⟩
def table : List U8 := (List.range 32).map fun i => output (BitVec.ofNat 8 (i%16))
end
end RustYmm
