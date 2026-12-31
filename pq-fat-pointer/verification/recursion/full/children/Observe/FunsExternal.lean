module
public import Observe.Types
public import ReaderBytes

@[expose] public section
namespace RustFullObserve
open Aeneas Aeneas.Std Result

abbrev H := RustFullReader.Slot
abbrev Triple := Array U64 3#usize
abbrev Bits := Array U64 64#usize

/-- Borrowing an immutable option gives the same payload. -/
def core.option.Option.as_ref {T : Type} (v : Option T) : Result (Option T) := ok v

def ops.Builder.zero (_ : ops.Builder) : Result U64 := ok 0#u64
def ops.Builder.num (_ : ops.Builder) (w : U64) : Result U64 := ok w
def ops.Builder.word (_ : ops.Builder) (w : U64) : Result U64 := ok w
def ops.xor (a b : U64) : Result U64 := ok (a ^^^ b)

def ops.bits64 (d : U64) : Result Bits :=
  ok (Array.from ((RustFullQuorum.parts 64 d.val).map (fun bit => UScalar.cast_fromBool .U64 bit))
    (by simp [RustFullQuorum.parts]))

/-- Packing on checked binary wires. The width and Boolean requirements
    cover all inputs made by bits64 in the nonce and query paths. -/
def ops.Builder.pack (_ : ops.Builder) (s : Slice U64) : Result U64 :=
  if s.val.length ≤ 64 ∧ ∀ x ∈ s.val, x.val ≤ 1 then
    ok ⟨BitVec.ofNat 64 (Compact.Full.Quorum.word (s.val.map (fun w => w.val != 0)))⟩
  else fail .assertionFailure

def ops.is_zero (w : U64) : Result Unit :=
  if w = 0#u64 then ok () else fail .panic

def ops.verifier.QUERY_GRINDING_BITS : Result U32 := ok 17#u32

def Reader.small (r : Reader) : RustFullReader.Reader := ⟨r.b,r.cv,r.pending⟩

/-- Delegate to the directly verified squeeze, retaining the remaining
    Reader state as untouched fields. -/
def Reader.squeeze [RustFullReader.BlockHash] (r : Reader) : Result (H × Reader) := do
  let (answer,state) ← r.small.squeeze
  ok (answer,{r with cv := state.cv, pending := state.pending})

end RustFullObserve
