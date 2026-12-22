module
public import WhirPolynomialReads
public import WhirQueryReads
public import WhirDeliver

/-! Adapter for the Reader trait in checked_host.rs.
    The state keeps the real RustNonce transcript, the complete vector of
    folds, and a separate record of the delayed weight closures. The
    trait dispatch, field type conversions and vector concatenation remain
    source-review boundaries. The three-coefficient branch and low-first
    query loop call the translated RustCheckedReads helpers directly.
    The checked controller only asks for count three. -/
@[expose] public section
namespace Compact.Portable.WhirFlow
open Aeneas Aeneas.Std Result WP RustPilot alloc.vec ScalarBridge RustNonce
open FlatSpec FlatProtocol FlatProtocol.Algebra WhirReads WhirHost WhirBatch WhirDispatch
set_option maxHeartbeats 1500000

structure Session (X : Type) where
  host : X
  folds : VectorE
  tape : ReaderNonce.T

abbrev Reader (X : Type) := Driver (Session X) Error E VectorE Root Indices Rows
abbrev Model (X : Type) := Image (Session X) Error VectorE Root Indices Rows
abbrev Held (X : Type) := X → List WhirArithmetic.Pending → Prop
variable {X : Type}

def image (p : Input) (held : Held X) : Model X where
  read s := s.tape.read
  progress s pt ds es := point s.folds = pt ∧ held s.host ds ∧ Progress p s.tape es
  digest := rootBytes
  point := point
  indices := indices
  opened := Opened
  powers := Powers
  authorized := Bound p.roots
  badRows := .WhirFinalQuery
  badTerminal := .WhirTerminal

def Session.update (s : Session X) (t : ReaderNonce.T) := {s with tape := t}

def reply {A B : Type} (s : Session X) (f : A → B)
    (result : Result (core.result.Result A Error × ReaderNonce.T)) :
    Result (core.result.Result B Error × Session X) := do
  let (x,t) ← result
  match x with
  | .Err err => ok (.Err err,s.update t)
  | .Ok y => ok (.Ok (f y),s.update t)

def collect (xs : List E) : Result VectorE :=
  if h : xs.length ≤ Usize.max then ok (Vec.from xs h) else fail .panic

def loop (s : Session X) (claim : E) (count n : Usize) :
    Result (core.result.Result (VectorE × E) Error × Session X) := do
  if count = 3#usize then
    let (out,u) ← RustCheckedReads.checked_reads.quadratic s.tape (RustCheckedReads.field.pack claim) n
    match out with
    | .Err err => ok (.Err err,s.update u)
    | .Ok (xs,y) =>
      ok (.Ok (WhirPolynomial.asPoint xs,RustCheckedReads.field.unpack y),s.update u)
  else fail .panic

def extend (s : Session X) (xs : VectorE) : Result (Usize × Session X) := do
  let zs ← collect (s.folds.val ++ xs.val)
  ok (zs.len,{s with folds := zs})

def read (r : Reader X) : Reader X :=
  { r with
    sumcheck := loop
    extend
    next_digest := fun s => reply s id (transcript.Transcript.next_digest s.tape)
    samples := fun s n => do
      let (xs,t) ← transcript.Transcript.samples s.tape n
      ok (vector xs,s.update t)
    next_scalar := fun s => reply s element (transcript.Transcript.next_scalar s.tape)
    next_scalars := fun s n => reply s vector (transcript.Transcript.next_scalars s.tape n)
    grind_check := fun s n => reply s id (transcript.Transcript.grind_check s.tape n)
    sample_queries := fun s d n => do
      let (qs,t) ← RustCheckedReads.checked_reads.queries s.tape d n
      ok (qs,s.update t)
    sample := fun s => do
      let (x,t) ← transcript.Transcript.sample s.tape
      ok (element x,s.update t)
    merkle := fun s root d qs w l =>
      reply s (fun xs => xs) (transcript.Transcript.merkle s.tape root d qs.deref w l) }

def driver (p : Input) (held : Held X) (r : Reader X) : Reader X :=
  WhirFold.driver .MultilinearSize (read r) (image p held)

end Compact.Portable.WhirFlow
