module
public import RustAdapters.Types
public import NativeFirst

/-! Links from the adapter projection to the existing independently
    translated transcript, controllers and first-pass diagnostic tags. -/
@[expose] public section
namespace RustAdapters
open Aeneas Aeneas.Std Result

def core.option.Option.ok_or_else {T E F : Type}
    (ops : core.ops.function.FnOnce F Unit E) (x : Option T) (f : F) :
    Result (core.result.Result T E) := do
  match x with
  | some a => ok (.Ok a)
  | none =>
    let err ← ops.call_once f ()
    ok (.Err err)

abbrev typed.other : Result typed.Error := ok RustWalk.CallerError.Other
def typed.Error.Insts.CoreConvertFromVerifierError.from (x : typed.VerifierError) :
    Result typed.Error := ok (.Verification x)

def scalar (x : RustNonce.field.E) : typed.E := ⟨x.c0,x.c1,x.c2⟩

def batch (xs : alloc.vec.Vec RustNonce.field.E) : alloc.vec.Vec typed.E :=
  alloc.vec.Vec.from (xs.val.map scalar) (by rw [List.length_map]; exact xs.property)

def convert {A B E : Type} (f : A → B) (r : core.result.Result A E) : core.result.Result B E :=
  match r with
  | .Err e => .Err e
  | .Ok x => .Ok (f x)

def typed.State.sample (t : typed.State) : Result (typed.E × typed.State) := do
  let (x,u) ← RustNonce.transcript.Transcript.sample t
  ok (scalar x,u)

abbrev typed.State.next_digest := RustNonce.transcript.Transcript.next_digest

def typed.State.next_scalar (t : typed.State) :
    Result (core.result.Result typed.E typed.VerifierError × typed.State) := do
  let (r,u) ← RustNonce.transcript.Transcript.next_scalar t
  ok (convert scalar r,u)

def typed.State.next_scalars (t : typed.State) (n : Usize) :
    Result (core.result.Result (alloc.vec.Vec typed.E) typed.VerifierError × typed.State) := do
  let (r,u) ← RustNonce.transcript.Transcript.next_scalars t n
  ok (convert batch r,u)

abbrev typed.State.grind_check := RustNonce.transcript.Transcript.grind_check
abbrev typed.State.merkle := RustNonce.transcript.Transcript.merkle

def oodReader {R E : Type} (r : OodReader R E) : RustRoster.OodReader R E where
  root t := do
    let (x,u,back) ← r.root t
    ok (x,back u)
  draw t := do
    let (u,back) ← r.draw t
    ok (back u)
  value t := do
    let (x,u,back) ← r.value t
    ok (x,back u)

/-- The only instantiation is the newtype over a single transcript borrow.
    Each generated method returns the identity restoration, checked separately. -/
def read_ood {R E : Type} (r : OodReader R E) (t : R) (n : Usize) :
    Result (core.result.Result (Array U8 32#usize) E × R × (R → R)) := do
  let (x,u) ← RustRoster.read_ood (oodReader r) t n
  ok (x,u,id)

def sampler {R : Type} (r : v5.geometry.Sampler R) : RustGeometry.Sampler R :=
  ⟨r.sample_words⟩

def positionError (e : RustGeometry.PositionError) : v5.geometry.AdapterPositionError :=
  match e with
  | .Depth => .Depth
  | .Index => .Index

def v5.geometry.positions {R : Type} (r : v5.geometry.Sampler R) (t : R) (d n : Usize) :
    Result (core.result.Result (alloc.vec.Vec U64) v5.geometry.AdapterPositionError × R) := do
  let (x,u) ← RustGeometry.positions (sampler r) t d n
  match x with
  | .Ok value => ok (.Ok value,u)
  | .Err e => ok (.Err (positionError e),u)

def introReader {R E : Type} (r : v5.intro.Reader R E) : RustIntro.Reader R E :=
  ⟨r.sample_one,r.values⟩

abbrev v5.intro.draw {R E : Type} (r : v5.intro.Reader R E) :=
  RustIntro.draw (introReader r)
abbrev v5.intro.rounds {R E : Type} (r : v5.intro.Reader R E) :=
  RustIntro.rounds (introReader r)
abbrev v5.level.schedule := RustLevel.schedule

def phaseReader {R E D Q : Type} (r : v5.phase.Reader R E D Q) :
    RustPhase.Reader R E D Q :=
  ⟨r.rounds,r.values,r.block,r.nonce,r.positions,r.draw_one,r.«open»⟩

abbrev v5.phase.run {R E D Q : Type} (r : v5.phase.Reader R E D Q) :=
  RustPhase.run (phaseReader r)

def outerReader {R E D S : Type} (r : v5.outer.Reader R E D S) :
    RustOuter.Reader R E D S :=
  ⟨r.schedule,r.phase⟩

end RustAdapters
