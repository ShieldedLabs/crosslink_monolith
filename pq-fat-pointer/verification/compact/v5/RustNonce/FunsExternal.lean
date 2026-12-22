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

/-- The only array iterator in this projection visits [low, high]. -/
def Array.Insts.CoreIterTraitsCollectIntoIteratorTIntoIter.into_iter
    {α : Type} {n : Usize} (a : Aeneas.Std.Array α n) : Result (core.array.iter.IntoIter α n) :=
  ok ⟨a.val⟩

def core.array.iter.IntoIter.Insts.CoreIterTraitsIteratorIterator.next
    {α : Type} {n : Usize} (i : core.array.iter.IntoIter α n) :
    Result (Option α × core.array.iter.IntoIter α n) :=
  match i.remaining with
  | [] => ok (none,i)
  | x :: xs => ok (some x,⟨xs⟩)

def alloc.vec.Vec.Insts.CoreDefaultDefault.default (α : Type) : Result (alloc.vec.Vec α) :=
  ok (alloc.vec.Vec.new α)

def compact.tape_scalar := RustRoster.tape_scalar
def compact.tape_root := RustRoster.tape_root
def compact.tape_sibling := RustRoster.tape_sibling
def compact.tape_back := RustRoster.tape_back

/-- The initial 64-byte message is IV followed by public input. Keep only
    the first half of the portable XOF, then reset the extracted buffer. -/
def proof_hash.Transcript.new (iv seed : Root) : Result proof_hash.Transcript := do
  let z ← TapeSponge.xof "FS/init" (by simp [TapeSponge.label]; decide +kernel)
    (rootBytes iv ++ rootBytes seed) (by simp [rootBytes])
  RustRoster.tape_buffer z.1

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

def compact.whir_parent := RustRoster.whir_parent

def compact.verifier_tape_init := RustRoster.verifier_tape_init
def compact.verifier_slot := RustRoster.verifier_slot
def compact.verifier_tape_absorb := RustRoster.verifier_tape_absorb
def compact.verifier_tape_squeeze := RustRoster.verifier_tape_squeeze
def compact.verifier_words := RustRoster.verifier_words

def compact.whir_leaf := RustRoster.whir_leaf

-- The exact v5 leaf width makes this generic fallback unreachable.
def proof_hash.leaf (input : Slice U8) : Result hash.Digest :=
  let out := Hash.hash "WHIR/leaf" (RustPilot.bytes input)
  ok (Array.from (out.map (fun b => (⟨b.toBitVec⟩ : U8)))
    (by simp [out,Hash.hash,Blake3Chunk.write]))

end RustNonce
