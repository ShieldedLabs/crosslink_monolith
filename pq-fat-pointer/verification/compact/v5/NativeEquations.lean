module
import all TapeBufferReader
public import NativeInstance
public import RustEquations.Funs

/-!
Native::read and Native::equations share a typed first-pass tape. The
projection retains the full Solver and both Kernel methods. The remaining
callback is read_equations, parametrized on the actual native instance.
-/
@[expose] public section
namespace Compact.Portable.NativeEquations
open Aeneas Aeneas.Std Result WP RustPilot RustEquations FlatSpec FlatProtocol FlatContract
set_option maxHeartbeats 1400000

abbrev Tape := v5.binding.Tape typed.Read
abbrev solve (s : SecondPass) :=
  @v5.Solver.Insts.Rust_equationsV5BindingReplayReadStatementInstance.solve s
abbrev read (s : SecondPass) := @v5.Native.Insts.Rust_equationsKernelTapeRead.read s
abbrev equations (s : SecondPass) := @v5.Native.Insts.Rust_equationsKernelTapeRead.equations s

def kernel (s : SecondPass) : RustRoster.Kernel Unit Tape where
  read := read s
  equations := equations s

def ops (s : SecondPass) : RustBinding.Replay Unit typed.Read typed.Statement typed.Instance where
  corecmpPartialEqInst := RustNonce.transcript.Read.Insts.CoreCmpPartialEqRead
  walk := NativeCaller.walk
  decode := NativeInstance.decode
  «instance» := NativeInstance.construct
  solve := solve s

def tape (t : Tape) : RustBinding.Tape typed.Read := ⟨t.values,t.tail⟩

def ordinary : core.result.Result typed.Read typed.Error → Option typed.Read
  | .Ok r => some r
  | .Err _ => none

theorem solve_eq (s : SecondPass) (ctx : typed.Instance) (tail : Slice U8) :
    solve s ctx tail = (do let out ← s.run ctx tail; ok (ordinary out)) := by
  change Aeneas.Std.bind (s.run ctx tail) _ = Aeneas.Std.bind (s.run ctx tail) _
  congr 1
  funext out
  cases out <;> rfl

/-- This is an identity between both extractions of the binding for every
    statement, roster, hints and tape, including all rejection branches. -/
theorem equations_eq (s : SecondPass) (st rows hints : Slice U8) (t : Tape) :
    equations s st rows hints t = RustBinding.equations (ops s) st rows hints (tape t) := by
  rfl

/-- Conversion of the retained record changes only its Lean carrier. -/
theorem read_eq (s : SecondPass) (n : Usize) (seed : Root) (p : Slice U8) :
    (do let out ← read s n seed p; ok (out.map tape)) =
      RustBinding.read (ops s) n seed p := by
  simp only [read,v5.Native.Insts.Rust_equationsKernelTapeRead.read,
    v5.binding.read,RustBinding.read,Aeneas.Std.bind_assoc]
  congr 1
  funext value
  cases value
  · rw [bind_ok]
    rfl
  · rw [Aeneas.Std.bind_assoc]
    congr 1
    funext v
    rw [bind_ok]
    rfl

def retained : TapeRelation Tape :=
  fun tail t es => Binding.retained (ReadStore.represents ReadStore.capture) tail (tape t) es

/-- The native read requires no hypothesis about equation solving. -/
theorem read_exact (s : SecondPass) (n : Usize) (seed : Root) (p : Slice U8) :
    read s n seed p ⦃ out => Reads (retained (bytes p)) out
      (readFrom n.val (rootBytes seed) (bytes p)) ⦄ := by
  obtain ⟨es,run,same⟩ := TapeBufferReader.found (NativeSchedule.replay_exact n seed p)
  have hw := NativeCaller.walk_checked n seed p
  rw [run,spec_ok,same] at hw
  unfold read v5.Native.Insts.Rust_equationsKernelTapeRead.read v5.binding.read
  apply spec_bind hw
  rintro (_ | v) h
  · exact (spec_ok _).mpr h
  · obtain ⟨events,seen,mapped⟩ := h
    apply spec_bind (Binding.copied _)
    intro t ht
    rw [spec_ok]
    exact ⟨events,seen,congrArg bytes ht,mapped⟩

/-- Exact callback specification for the remaining equation pass. It requires
    a returned ordinary outcome on every admitted input with the supplied
    roster root, including when the submitted suffix fails to parse. -/
def SecondLaw (s : SecondPass) : Prop :=
  ∀ (i : Input), rosterDigest i.r = i.s.rosterRoot → ∀ ctx, NativeInstance.Matches ctx i →
    s.run ctx i.tail ⦃ out =>
      Reads (ReadStore.represents ReadStore.capture (bytes i.tail)) (ordinary out)
        (TwoPass.solve (TwoPass.input i) i.tail) ⦄

theorem contracts (s : SecondPass) (second : SecondLaw s) :
    Binding.Contracts (ops s) (ReadStore.represents ReadStore.capture) where
  compare := ReadStore.records
  walk i _ n seed hn hs := by
    have count : (bytes i.hints).length / 80 = i.s.signers.card := by rw [i.count]; omega
    have eq : readFrom n.val (rootBytes seed) (bytes i.tail) = i.events := by
      rw [hs,Standard.contents,i.statement,i.roster,Input.events,readEvents,count,hn]
      rfl
    obtain ⟨es,run,same⟩ := TapeBufferReader.found (NativeSchedule.replay_exact n seed i.tail)
    have first := NativeCaller.walk_checked n seed i.tail
    rw [run,spec_ok,same,eq] at first
    exact first
  build i root := by
    obtain ⟨st,ctx,decoded,constructed,_,matchesCtx⟩ := NativeInstance.build i
    refine ⟨st,ctx,decoded,constructed,?_⟩
    intro t es hr repr
    unfold Input.events at hr
    change solve s ctx i.tail ⦃ _ => _ ⦄
    rw [solve_eq]
    apply spec_bind (second i root ctx matchesCtx)
    intro result hx
    rw [spec_ok]
    apply ReadStore.consistent ReadStore.capture _ es t repr
    simp only [TwoPass.solve,TwoPass.input,hr,PathLink.check_eq] at hx
    cases b : Compact.equations i.s i.r (bytes i.hints) es <;> simpa [b,guard] using hx

theorem laws (s : SecondPass) (second : SecondLaw s) :
    Laws (kernel s) retained where
  reader i _ n seed hn hs := by
    have count : (bytes i.hints).length / 80 = i.s.signers.card := by rw [i.count]; omega
    have eq : readFrom n.val (rootBytes seed) (bytes i.tail) = i.events := by
      rw [hs,Standard.contents,i.statement,i.roster,Input.events,readEvents,count,hn]
      rfl
    exact eq ▸ read_exact s n seed i.tail
  algebra i root t es hr ht := by
    change equations s i.st i.rows i.hints t ⦃ _ => _ ⦄
    rw [equations_eq]
    exact (Binding.laws (ops s) (contracts s second)).algebra i root (tape t) es hr ht

theorem agreement (s : SecondPass) (second : SecondLaw s) (c : Config) (r : Request) :
    run (kernel s) c r = reference c r := Portable.agreement (laws s second) c r

end Compact.Portable.NativeEquations
