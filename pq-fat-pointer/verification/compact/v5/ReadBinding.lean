module
import all TapeBufferReader
public import ReadLayout
public import NativeSchedule

/-!
The two native passes compare Read vectors, while the independent equations
use events. Agreement of the two projections for the same suffix suffices.
There is no requirement to recover the event log from the stored vectors.
-/
@[expose] public section
namespace Compact.Portable.ReadStore
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol FlatContract RustNonce
set_option maxHeartbeats 640000

abbrev Capture := Bytes → List Event → Option Contents

def represents (capture : Capture) : TapeRelation Read :=
  fun tail raw es => capture tail es = some (view raw)

theorem unique (capture : Capture) (tail : Bytes) (es : List Event)
    (x y : Read) (hx : represents capture tail x es) (hy : represents capture tail y es) :
    x = y :=
  view_inj (Option.some.inj (hx.symm.trans hy))

theorem consistent (capture : Capture) (tail : Bytes) (es : List Event)
    (t : Read) (h : represents capture tail t es)
    (x : Option Read) (b : Bool)
    (mapped : Reads (represents capture tail) x (if b then some es else none)) :
    x = some t ↔ b = true := by
  cases x with
  | none =>
    cases b <;> simp_all [Reads]
  | some y =>
    rcases mapped with ⟨es',matched,seen⟩
    cases b with
    | false => contradiction
    | true =>
      have eq : es = es' := Option.some.inj matched
      subst es'
      simp [unique capture tail es y t seen h]

structure Passes where
  first : Usize → Root → Slice U8 → Result (Option Read)
  second : TwoPass.Inputs → Slice U8 → Result (Option Read)

def ops (p : Passes) : RustBinding.Replay Unit Read RustDecode.Fields TwoPass.Inputs where
  corecmpPartialEqInst := transcript.Read.Insts.CoreCmpPartialEqRead
  walk := p.first
  decode := RustDecode.statement
  «instance» := TwoPass.parse
  solve := p.second

/-- These two obligations remain to connect the optimized callbacks. Each
    compares a complete return value, including rejection, with one pass of
    the checked implementation. Failure or divergence violates the contract. -/
structure Corresponds (p : Passes) (capture : Capture) : Prop where
  first (n : Usize) (seed : Root) (tail : Slice U8) :
    NativeSchedule.replay n seed tail ⦃ es =>
      p.first n seed tail ⦃ out => Reads (represents capture (bytes tail)) out es ⦄ ⦄
  second (i : Input) (root : rosterDigest i.r = i.s.rosterRoot) :
    p.second (TwoPass.input i) i.tail ⦃ out =>
      Reads (represents capture (bytes i.tail)) out
        (TwoPass.solve (TwoPass.input i) i.tail) ⦄

variable {p : Passes} {capture : Capture}

theorem contracts (h : Corresponds p capture) :
    Binding.Contracts (ops p) (represents capture) where
  compare := records
  walk i _ n seed hn hs := by
    have count : (bytes i.hints).length / 80 = i.s.signers.card := by rw [i.count]; omega
    have eq : readFrom n.val (rootBytes seed) (bytes i.tail) = i.events := by
      rw [hs,Standard.contents,i.statement,i.roster,Input.events,readEvents,count,hn]
      rfl
    obtain ⟨es,run,same⟩ := TapeBufferReader.found (NativeSchedule.replay_exact n seed i.tail)
    have first := h.first n seed i.tail
    rw [run,spec_ok,same,eq] at first
    exact first
  build i root := by
    obtain ⟨out,read,f,rfl,hf⟩ := TapeBufferReader.found
      (ReaderDecode.statement_encoded i.st i.s i.statement)
    refine ⟨f,TwoPass.input i,read,TwoPass.parse_eq i f hf,?_⟩
    intro t es hr repr
    unfold Input.events at hr
    apply spec_mono (h.second i root)
    intro x hx
    apply consistent capture _ es t repr
    simp only [TwoPass.solve,TwoPass.input,hr,PathLink.check_eq] at hx
    cases b : Compact.equations i.s i.r (bytes i.hints) es <;> simpa [b,guard] using hx

def kernel (p : Passes) := Binding.kernel (ops p)

theorem agreement (h : Corresponds p capture) (c : Config) (r : Request) :
    run (kernel p) c r = reference c r :=
  Binding.agreement _ (contracts h) c r

theorem children (h : Corresponds p capture) (v f : Usize) (args s x t y : Slice U8) :
    RustRoster.check_children (kernel p) v f args s x t y ⦃ yes =>
      yes = true ↔ Pair.Relation (config v f args) ⟨bytes s,bytes t⟩ ⟨bytes x,bytes y⟩ ⦄ :=
  Binding.children _ (contracts h) v f args s x t y

end Compact.Portable.ReadStore
