module
public import NamedConstruct
public import NamedTape

@[expose] public section
namespace NamedRoster.Solver
open Aeneas Aeneas.Std Result WP RustPilot
open Compact.Portable.Standard (Root rootBytes)
open Compact.Portable

structure Input where
  key : List Nat
  paths : List PathReader.Path
  seed : Bytes

def input (ctx : RustInstance.Instance) : Input :=
  ⟨PathWords.limbs ctx.key, PathVector.view ctx.paths, rootBytes ctx.seed⟩

def decode (st : Bytes) : Option Bytes :=
  if st.length = 238 then some st else none

def prepare (st rows hints : Bytes) : Option Input := do
  let valid ← PathInput.expected st rows hints
  let paths ← valid.toOption
  let seed ← Driver.seed st rows hints
  some ⟨PathWords.digestWords (Instance.voteIdentity st), paths, seed⟩

structure Operations (T : Type) where
  walk : Usize → Root → Slice U8 → Result (Option T)
  solve : RustInstance.Instance → Slice U8 → Result (Option T)
  compare : core.cmp.PartialEq T T

def native {T : Type} (ops : Operations T) :
    RustBinding.Replay Unit T RustInstance.statement.Statement RustInstance.Instance where
  walk := ops.walk
  decode := Instance.decode
  «instance» := Instance.construct
  solve := ops.solve
  corecmpPartialEqInst := ops.compare

structure Specification (V : Type) where
  walk : Nat → Bytes → Bytes → Option V
  solve : Input → Bytes → Option V
  equal : V → V → Bool

def reference {V : Type} (spec : Specification V) : Tape.Passes Bytes Input V where
  walk := spec.walk
  decode := decode
  build := prepare
  solve := spec.solve
  equal := spec.equal

theorem decode_checked (raw : Slice U8) :
    Instance.decode raw ⦃ out => out.map Instance.canonical = decode (bytes raw) ⦄ := by
  apply spec_mono (Instance.decoded raw)
  intro out h
  cases out with
  | none =>
    have invalid : (bytes raw).length ≠ 238 := h
    simp only [decode, Option.map_none, invalid, ↓reduceIte]
  | some s =>
    obtain ⟨len, fields⟩ := h
    simp [decode, len, Instance.canonical_eq _ _ len fields]

private theorem prepare_exact {ctx : RustInstance.Instance} {st rows hints tail : Bytes}
    (admitted : Read.parts st (rows ++ hints ++ tail) = some (rows, hints, tail))
    (formed : Instance.Matches ctx st rows hints) :
    prepare st rows hints = some (input ctx) := by
  simp only [prepare, PathInput.admitted_layout admitted,
    Except.toOption, formed.seed, input, formed.key, formed.paths]
  rfl

theorem build_checked (raw rows hints tail : Slice U8) (st : RustInstance.statement.Statement)
    (admitted : Read.parts (bytes raw) (bytes rows ++ bytes hints ++ bytes tail) =
      some (bytes rows, bytes hints, bytes tail))
    (decoded : Instance.decode raw = ok (some st)) :
    Instance.construct st rows hints ⦃ out => out.map input =
      prepare (Instance.canonical st) (bytes rows) (bytes hints) ⦄ := by
  have fields := Instance.decoded raw
  rw [decoded, spec_ok] at fields
  obtain ⟨size, parsed⟩ := fields
  apply spec_mono (Instance.admitted raw rows hints tail st parsed admitted)
  rintro out ⟨ctx, rfl, formed⟩
  rw [Instance.canonical_eq _ _ size parsed, prepare_exact admitted formed]
  rfl

structure ProofBody {T V : Type} (ops : Operations T) (spec : Specification V) where
  values : T → V
  walk (n : Usize) (seed : Root) (tail : Slice U8) :
    ops.walk n seed tail ⦃ out => out.map values = spec.walk n.val (rootBytes seed) (bytes tail) ⦄
  solve (ctx : RustInstance.Instance) (tail : Slice U8) :
    ops.solve ctx tail ⦃ out => out.map values = spec.solve (input ctx) (bytes tail) ⦄
  compare (a b : T) : ops.compare.eq a b ⦃ out => out = spec.equal (values a) (values b) ⦄

structure ReachedProofBody {T V : Type} (ops : Operations T) (spec : Specification V) where
  values : T → V
  walk (n : Usize) (seed : Root) (tail : Slice U8) :
    ops.walk n seed tail ⦃ out => out.map values = spec.walk n.val (rootBytes seed) (bytes tail) ⦄
  solve (ctx : RustInstance.Instance) (tail : Slice U8) (_ : Tape.Invocation (native ops) ctx tail) :
    ops.solve ctx tail ⦃ out => out.map values = spec.solve (input ctx) (bytes tail) ⦄
  compare (a b : T) : ops.compare.eq a b ⦃ out => out = spec.equal (values a) (values b) ⦄

def ProofBody.reached {T V : Type} {ops : Operations T} {spec : Specification V}
    (body : ProofBody ops spec) : ReachedProofBody ops spec where
  values := body.values
  walk := body.walk
  solve ctx tail _ := body.solve ctx tail
  compare := body.compare

def correspondence {T V : Type} {ops : Operations T} {spec : Specification V}
    (body : ReachedProofBody ops spec) : Tape.ReachedCorrespondence (native ops) (reference spec) where
  values := body.values
  statement := Instance.canonical
  context := input
  walk := body.walk
  decode := decode_checked
  build := build_checked
  solve := body.solve
  compare := body.compare

theorem verify_for_invoked {T V : Type} {ops : Operations T} {spec : Specification V}
    (body : ReachedProofBody ops spec) (version profile : Usize)
    (params expected : Slice U8) (pin : Bool) (statement packet : Slice U8) :
    RustRoster.verify_for (Tape.native (native ops)) version profile params expected pin statement packet ⦃ out =>
      out = Driver.verifyFor (Tape.backend (reference spec)) version.val profile.val (bytes params)
        (bytes expected) pin (bytes statement) (bytes packet) ⦄ :=
  Tape.verify_for_reached (correspondence body) version profile params expected pin statement packet

theorem verify_for {T V : Type} {ops : Operations T} {spec : Specification V}
    (body : ProofBody ops spec) (version profile : Usize)
    (params expected : Slice U8) (pin : Bool) (statement packet : Slice U8) :
    RustRoster.verify_for (Tape.native (native ops)) version profile params expected pin statement packet ⦃ out =>
      out = Driver.verifyFor (Tape.backend (reference spec)) version.val profile.val (bytes params)
        (bytes expected) pin (bytes statement) (bytes packet) ⦄ :=
  verify_for_invoked body.reached version profile params expected pin statement packet

end NamedRoster.Solver
