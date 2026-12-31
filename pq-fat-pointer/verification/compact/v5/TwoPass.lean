module
import all TapeBufferReader
public import ReplayBinding
public import PathLink
public import PathVector

/-!
An executable instance of the two-pass adapter. The first pass uses a chosen
proved reader. The second replays the reference equations on the retained
bytes and returns the corresponding events only on successful exhaustion.
The production Read representation and optimized arithmetic are separate.
-/
@[expose] public section
namespace Compact.Portable.TwoPass
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatContract FlatProtocol
set_option maxHeartbeats 900000

deriving instance DecidableEq for FlatProtocol.Level
deriving instance DecidableEq for FlatProtocol.Event

structure Inputs where
  statement : Statement
  rows : Roster statement
  hints : Bytes
  paths : List PathReader.Path

def parse (f : RustDecode.Fields) (rows hints : Slice U8) : Result (Option Inputs) := do
  let s := TypedStatement.toStatement f
  match decodeRows s (bytes rows) with
  | none => ok none
  | some r => do
    let n ← lift (UScalar.cast .Usize f.seats)
    let out ← RustPaths.read_vec n f.bitmap rows hints
    match out with
    | .Err _ => ok none
    | .Ok paths => ok (some ⟨s,r,bytes hints,PathVector.view paths⟩)

def input (i : Input) : Inputs :=
  ⟨i.s,i.r,bytes i.hints,PathReader.expected i⟩

theorem parse_eq (i : Input) (f : RustDecode.Fields) (hf : ReaderDecode.Matches f i.s) :
    parse f i.rows i.hints = ok (some (input i)) := by
  have projected := TypedStatement.exact_fields.mpr hf
  obtain ⟨n,hc,hn⟩ := TapeBufferReader.found
    (UScalar.cast_inBounds_spec .Usize f.seats (by scalar_tac))
  obtain ⟨out,actual,v,same,_,view,_⟩ := TapeBufferReader.found (PathVector.admitted i f hf n hn)
  subst out
  rw [parse,projected]
  simp only [i.roster,decodeRows_encoded,hc,actual,bind_ok,view,input]

def solve (x : Inputs) (tail : Slice U8) : Option (List Event) := do
  let es ← readEvents x.statement.encode (rosterBytes x.rows) x.hints (bytes tail)
  guard (PathLink.check x.paths x.statement x.rows x.hints es)
  return es

variable (first : RustRoster.Kernel Unit (List Event))

def ops : RustBinding.Replay Unit (List Event) RustDecode.Fields Inputs where
  corecmpPartialEqInst := { eq := fun a b => ok (decide (a = b)) }
  walk := first.read
  decode := RustDecode.statement
  «instance» := parse
  solve x tail := ok (solve x tail)

theorem contracts (law : Laws first (fun _ => Eq)) :
    Binding.Contracts (ops first) (fun _ => Eq) where
  walk := law.reader
  build i _ := by
    obtain ⟨out,read,f,rfl,hf⟩ := TapeBufferReader.found
      (ReaderDecode.statement_encoded i.st i.s i.statement)
    refine ⟨f,input i,read,parse_eq i f hf,?_⟩
    rintro t es hr rfl
    unfold Input.events at hr
    simp only [ops,spec_ok,solve,input,hr,PathLink.check_eq]
    cases h : Compact.equations i.s i.r (bytes i.hints) t <;> simp [guard, h]
  compare x y := by simp [ops]

def kernel := Binding.kernel (ops first)

theorem kernel_laws (law : Laws first (fun _ => Eq)) :
    Laws (kernel first) (Binding.retained (fun _ => Eq)) :=
  Binding.laws _ (contracts first law)

theorem agreement (law : Laws first (fun _ => Eq)) (c : Config) (r : Request) :
    run (kernel first) c r = reference c r :=
  Portable.agreement (kernel_laws first law) c r

theorem kernel_refines (law : Laws first (fun _ => Eq)) :
    Refines candidate slice64 (run (kernel first)) :=
  portable_refines (kernel_laws first law) _

theorem children (law : Laws first (fun _ => Eq)) (v f : Usize) (args s p t q : Slice U8) :
    RustRoster.check_children (kernel first) v f args s p t q ⦃ yes =>
      yes = true ↔ Pair.Relation (config v f args) ⟨bytes s,bytes t⟩ ⟨bytes p,bytes q⟩ ⦄ :=
  Pair.translated (kernel_laws first law) v f args s p t q

end Compact.Portable.TwoPass
