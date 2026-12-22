module
public import Reduce.Types
public import RustActive.Bridge
@[expose] public section
namespace RustReduceStack
open Aeneas Aeneas.Std Result
noncomputable section

abbrev rc := RustNonce.transcript.Transcript
abbrev Digest := RustNonce.hash.Digest
def decode (e : RustNonce.field.E) : ops.E := ⟨e.c0,e.c1,e.c2⟩
abbrev Step (α : Type) := Result (core.result.Result α ops.Error × ops.Transcript)

def lower {α β : Type} (f : α → β)
    (body : Result (core.result.Result α RustNonce.TranscriptVerifierError × rc)) : Step β := do
  let (result,t) ← body
  match result with
  | .Ok a => ok (.Ok (f a),t)
  | .Err _ => ok (.Err 1#u8,t)

def ops.Transcript.new := RustNonce.transcript.Transcript.new
def ops.Transcript.next_digest (t : rc) : Step Digest :=
  lower id (RustNonce.transcript.Transcript.next_digest t)
def ops.Transcript.next_scalar (t : rc) : Step ops.E :=
  lower decode (RustNonce.transcript.Transcript.next_scalar t)
def ops.Transcript.sample (t : rc) : Result (ops.E × rc) := do
  let (e,t') ← RustNonce.transcript.Transcript.sample t
  ok (decode e,t')
def ops.Transcript.samples (t : rc) (n : Usize) : Result (alloc.vec.Vec ops.E × rc) := do
  let (es,t') ← RustNonce.transcript.Transcript.samples t n
  ok (alloc.vec.Vec.from (es.val.map decode) (by simp),t')

def ops.active_weight (p : Slice ops.F) (n : Usize) : Result ops.F := do
  let q : Slice RustActive.field.gf2_64x3.F192 := Slice.from
    (p.val.map (fun x => RustActive.ofE (RustWide.toE x))) (by simp)
  let z ← RustActive.active_weight q n
  ok (RustWide.ofE (RustActive.toE z))

def ops.batch_slice := @RustBatch.batch_slice
def ops.claim_eq := RustBatch.claim_eq
def ops.RingWeight.at := RustRing.ring_switch_with.closure.Insts.CoreOpsFunctionFnTupleShared0SliceEE.call
def ops.verifier.ring_switch (p : alloc.vec.Vec ops.E) (s : Slice ops.E) (t : rc) :
    Result ((ops.E × ops.RingWeight) × rc) := do
  let (r,t') ← ops.Transcript.samples t 16#usize
  let y ← RustRing.ring_switch_with p s r.deref
  ok (y,t')

class Callbacks where
  verify_scaled : rc → ops.Reduction → ops.F → Step ops.BlakeOpening
  verify : {α : Type} → ops.Circuit α → rc → α → ops.BlakeOpening →
    Step (alloc.vec.Vec ops.E × alloc.vec.Vec ops.E)
  verify_points : {α : Type} → ops.Circuit α → rc → α → Slice ops.F → ops.F →
    Step (alloc.vec.Vec (alloc.vec.Vec ops.E × ops.E))

def liftReduction (r : RustReduction.Reduction) : ops.Reduction :=
  ⟨r.point,r.weights,r.selector,r.claim⟩

def ops.read_sumcheck (t : rc) (log : Usize) : Step ops.Reduction := do
  let (output,next) ← RustStackTape.read_sumcheck t log
  match output with
  | .Ok r => ok (.Ok (liftReduction r),next)
  | .Err _ => ok (.Err 1#u8,next)
abbrev ops.gkr.verify_scaled [c : Callbacks] := c.verify_scaled
abbrev ops.packing.verify [c : Callbacks] := @c.verify
abbrev ops.packing.verify_points [c : Callbacks] := @c.verify_points

end
end RustReduceStack
