module
public import RustNonce.Types
public import TapeBufferReader
/-!
Handwritten contracts for the external calls used by this projection only.
Aeneas returns the mutable borrow from the sample closure as a second
component. The generic template omits it. The two local FnOnce signatures
below distinguish that closure from the pure mask closure.
-/
@[expose] public section
namespace RustNonce
open Aeneas Aeneas.Std Result
open Compact.Portable FlatSpec FlatProtocol

class ClosureResult (F : Type) where
  out : Type → Type

instance : ClosureResult proof_hash.Transcript := ⟨fun T => T × proof_hash.Transcript⟩
instance : ClosureResult Unit := ⟨id⟩

structure core.ops.function.FnOnce (F Arg T : Type) [ClosureResult F] where
  call_once : F → Arg → Result (ClosureResult.out F T)

def core.option.Option.unwrap_or_else {T : Type}
    (f : core.ops.function.FnOnce proof_hash.Transcript Unit T)
    (o : Option T) (s : proof_hash.Transcript) : Result (T × proof_hash.Transcript) :=
  match o with
  | some x => ok (x, s)
  | none => f.call_once s ()

def core.option.Option.map_or {T U : Type} (f : core.ops.function.FnOnce Unit T U)
    (o : Option T) (fallback : U) (c : Unit) : Result U :=
  match o with
  | some x => f.call_once c x
  | none => ok fallback

def core.num.U64.checked_shl (x : U64) (n : U32) : Result (Option U64) :=
  ok (if n.val < 64 then
    some (UScalar.ofNatCore ((x.val <<< n.val) % 2^64) (Nat.mod_lt _ (by decide)))
    else none)

def compact.tape_scalar := RustRoster.tape_scalar

/-- The production Step callback is modeled by the existing portable
    implementation. Its equivalence to native BLAKE3 remains an obligation. -/
def proof_hash.Transcript.absorb (t : proof_hash.Transcript)
    (limbs : Array U64 3#usize) (tag : U64) : Result proof_hash.Transcript := do
  massert (tag != 0#u64)
  let a ← Array.index_usize limbs 0#usize
  let b ← Array.index_usize limbs 1#usize
  let c ← Array.index_usize limbs 2#usize
  RustRoster.tape_absorb TapeBuffer.portable t (TapeBufferReader.encode (a,b,c) tag.val)

def word (p : Bytes) : U64 :=
  UScalar.ofNatCore (low 8 p % 2^64) (Nat.mod_lt _ (by decide))

def proof_hash.Transcript.squeeze (t : proof_hash.Transcript) :
    Result (Array U64 4#usize × proof_hash.Transcript) := do
  let (out, t') ← RustRoster.tape_squeeze TapeBuffer.portable t
  let p := Compact.Portable.rootBytes out
  ok (Array.make 4#usize [word p, word (p.drop 8), word (p.drop 16), word (p.drop 24)], t')
end RustNonce
