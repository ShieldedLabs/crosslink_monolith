module
public import GkrControl.Types
@[expose] public section
namespace RustGkrControl
open Aeneas Aeneas.Std Result alloc.vec
noncomputable section

def ops.F192.Insts.CoreCloneClone.clone (x : ops.F192) : Result ops.F192 := ok x
def ops.F192.ZERO := RustReduction.ops.F192.ZERO
def ops.F192.Insts.CoreCmpPartialEqF192.eq := RustReduction.ops.F192.Insts.CoreCmpPartialEqF192.eq
def ops.F192.Insts.CoreOpsArithAddF192F192.add := RustWide.add
def ops.F192.Insts.CoreOpsArithMulF192F192.mul := RustWide.mul
def ops.F192.new (x y z : U64) : Result ops.F192 := ok ⟨x,y,z⟩
def ops.VerifierError.Blake3 : Result ops.VerifierError := ok RustNonce.TranscriptVerifierError.Blake3
def ops.Reduction.claim (r : ops.Reduction) : Result ops.F192 := ok (RustReduction.Reduction.claim r)
def ops.read_layer := RustGkrTape.read_layer
def ops.wiring [c : Callbacks] := c.wiring
def ops.check_linear [c : Callbacks] := c.check

def scalarWords (x : RustNonce.field.E) : ops.E := ⟨x.c0,x.c1,x.c2⟩

def vectorMap {A B : Type} (f : A → B) (v : Vec A) : Vec B :=
  Vec.from (v.val.map f) (by rw [List.length_map]; exact v.property)

def ops.Transcript.next_scalar (t : ops.Transcript) :
    Result (core.result.Result ops.E ops.VerifierError × ops.Transcript) := do
  let (result, after) ← RustNonce.transcript.Transcript.next_scalar t
  match result with
  | .Ok value => ok (.Ok (scalarWords value), after)
  | .Err error => ok (.Err error, after)

def ops.Transcript.sample (t : ops.Transcript) : Result (ops.E × ops.Transcript) := do
  let (value, after) ← RustNonce.transcript.Transcript.sample t
  ok (scalarWords value, after)

def ops.Transcript.samples (t : ops.Transcript) (n : Usize) :
    Result (Vec ops.E × ops.Transcript) := do
  let (xs, after) ← RustNonce.transcript.Transcript.samples t n
  ok (vectorMap scalarWords xs, after)

def ops.Transcript.next_scalars (t : ops.Transcript) (n : Usize) :
    Result (core.result.Result (Vec ops.E) ops.VerifierError × ops.Transcript) := do
  let (result, after) ← RustNonce.transcript.Transcript.next_scalars t n
  match result with
  | .Ok xs => ok (.Ok (vectorMap scalarWords xs), after)
  | .Err error => ok (.Err error, after)

def expand (x : ops.E) : ops.F192 := ⟨x.c0,x.c1,x.c2⟩
def ops.converted (xs : Vec ops.E) : Result (Vec ops.F192) := ok (vectorMap expand xs)

def collect (xs : List ops.F192) : Result (Vec ScalarBridge.E) :=
  if h : xs.length ≤ Usize.max then
    ok (Vec.from (xs.map RustWide.toE) (by rw [List.length_map]; exact h))
  else fail .panic

/-- The order of extension is different for the two points in gkr::opening. -/
def ops.opening (r : ops.Reduction) (p s m : Vec ops.F192)
    (limbs : Array ops.F192 2#usize) : Result ops.BlakeOpening := do
  let point ← collect (p.val ++ r.point.val)
  let memory ← collect (r.point.val ++ m.val)
  let lo ← Array.index_usize limbs 0#usize
  let hi ← Array.index_usize limbs 1#usize
  let zero ← ops.F192.ZERO
  ok ⟨point, vectorMap RustWide.toE s, memory,
    Array.make 3#usize [RustWide.toE lo,RustWide.toE hi,RustWide.toE zero]⟩

end
end RustGkrControl
