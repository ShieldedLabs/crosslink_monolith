module
public import Keyed.Types
public import ReaderBytes

@[expose] public section
namespace RustFullKeyed
open Aeneas Aeneas.Std Result

abbrev Slot := RustFullReader.Slot
abbrev Block := RustFullReader.Block
abbrev Key := RustFullReader.Key
abbrev CompInput := Array U64 14#usize

class Compress where
  run : CompInput → Result Block

def ops.builder (_ : U64) : Result ops.Builder := ok ()
def ops.Builder.zero (_ : ops.Builder) : Result U64 := ok 0#u64
def ops.Builder.num (_ : ops.Builder) (x : U64) : Result U64 := ok x
def ops.Builder.compress [c : Compress] (_ : ops.Builder) (io : CompInput) :
    Result Block := c.run io

def keyWords (key : Key) : Slot :=
  Array.from ((List.range 4).map (fun i => (⟨BitVec.ofNat 64 (RosterSpec.le
    (((key.val.drop (8*i)).take 8).map (fun x => UInt8.ofNat x.val)))⟩ : U64)))
    (by simp)

def ops.constant (_ : ops.Builder) (key : Key) : Result Slot := ok (keyWords key)
def ops.low (x : Block) : Result Slot := ok (RustFullReader.lowHalf x)

end RustFullKeyed
