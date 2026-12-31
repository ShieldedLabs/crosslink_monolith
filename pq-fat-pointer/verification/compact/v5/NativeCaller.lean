module
import all TapeBufferReader
public import RustWalk.Funs

/-!
Checked first-pass entry points of the native v5 verifier.
The projection retains the caller bodies, including Rust error propagation
and the successful suffix copy. The external adapters are in RustWalk.
-/
@[expose] public section
namespace Compact.Portable.NativeCaller
open Aeneas Aeneas.Std Result WP RustPilot ReaderNonce ReaderTranscript RustWalk
open FlatSpec FlatProtocol FlatContract
set_option maxHeartbeats 1300000

abbrev walk := v5.Solver.Insts.Rust_walkV5BindingReplayRead.walk
abbrev read := v5.Native.Insts.Rust_walkKernelTapeRead.read

private theorem same_step {A B : Type} {x : Result A} {f g : A → Result B}
    (k : ∀ a, f a = g a) : (Aeneas.Std.bind x f) = (Aeneas.Std.bind x g) := by
  rw [funext k]

local macro "dispatch" : tactic => `(tactic|
  simp only [RustWalk.core.option.Option.ok_or_else,
    RustWalk.core.result.Result.ok,
    v5.walk.closure.Insts.CoreOpsFunctionFnOnceTupleCallerError,
    v5.walk.closure.Insts.CoreOpsFunctionFnOnceTupleCallerError.call_once,
    v5.walk.closure_1.Insts.CoreOpsFunctionFnOnceTupleCallerError,
    v5.walk.closure_1.Insts.CoreOpsFunctionFnOnceTupleCallerError.call_once,
    core.result.Result.Insts.CoreOpsTry.branch,
    core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual,
    CallerError.Insts.CoreConvertFromVerifierError,
    CallerError.Insts.CoreConvertFromVerifierError.from,
    core.convert.FromSame,core.convert.FromSame.from,
    uncurry_apply_pair,bind_tc_eq,bind_ok,Aeneas.Std.bind_assoc])

theorem walk_eq (n : Usize) (seed : Root) (p : Slice U8) :
    walk n seed p =
      ReaderOpening.first CallerError.Verification (fun _ => CallerError.Other)
        CallerError.Other n seed p := by
  obtain ⟨iv,eq,_⟩ := found TapeSponge.v5_iv
  simp only [walk, v5.Solver.Insts.Rust_walkV5BindingReplayRead.walk,
    v5.walk,v5.RATE,v5.iv,typed.v5_initial_domain,ReaderOpening.first,eq,
    NativeWalk.first,NativeWalk.checked,NativeWalk.header,NativeWalk.finish,
    typed.ood.read,NativeAdapters.ood_read,typed.intro.run,NativeAdapters.intro_reader,
    typed.outer.run,NativeAdapters.outer_reader,FrontReader.first,Aeneas.Std.bind_assoc,bind_ok]
  apply same_step
  rintro (_|⟨log,block,groups,high,mu,lanes⟩) <;> dispatch
  apply same_step
  rintro (_|counts) <;> dispatch
  apply same_step
  intro t
  apply same_step
  rintro ⟨(_|_),u⟩ <;> dispatch
  apply same_step
  rintro ⟨(_|_),w⟩ <;> dispatch
  apply same_step
  rintro ⟨(_|_),z⟩ <;> dispatch
  apply same_step
  intro status
  cases status <;> dispatch

/-- The first field of ReadStore.Corresponds, with the extracted solver.
    Includes unsupported counts and malformed suffixes. -/
theorem walk_checked (n : Usize) (seed : Root) (p : Slice U8) :
    NativeSchedule.replay n seed p ⦃ es =>
      walk n seed p ⦃ out =>
        Reads (ReadStore.represents ReadStore.capture (bytes p)) out es ⦄ ⦄ := by
  rw [walk_eq]
  exact ReaderOpening.first_checked ..

/-- Both retained fields are exact. A rejected suffix has no native tape. -/
theorem read_exact (n : Usize) (seed : Root) (p : Slice U8) :
    read n seed p ⦃ out =>
      Reads (fun t es => t.tail.deref = p ∧
        ReadStore.represents ReadStore.capture (bytes p) t.values es)
        out (readFrom n.val (rootBytes seed) (bytes p)) ⦄ := by
  obtain ⟨es,run,same⟩ := TapeBufferReader.found (NativeSchedule.replay_exact n seed p)
  have first := walk_checked n seed p
  rw [run,spec_ok,same] at first
  unfold read v5.Native.Insts.Rust_walkKernelTapeRead.read v5.binding.read
  apply spec_bind first
  rintro (_ | v) hw
  · exact (spec_ok _).mpr hw
  · obtain ⟨events,seen,mapped⟩ := hw
    apply spec_bind (Binding.copied _)
    intro t ht
    rw [spec_ok]
    exact ⟨events,seen,ht,mapped⟩

/-- At the call in compact::verify, the admitted rows and hints fix the seed
    and signer count. Neither value needs to be supplied as a premise. -/
theorem admitted (i : Input) :
    RustRoster.statement_hash i.st i.rows i.hints ⦃ out =>
      ∃ seed, out = some seed ∧
        rootBytes seed = Hash.hash "flat/input" (Standard.contents (i.st,i.rows,i.hints)) ∧
        i.hints.len / 80#usize ⦃ n =>
          n.val = i.s.signers.card ∧
          read n seed i.tail ⦃ answer =>
            Reads (fun t es => t.tail.deref = i.tail ∧
              ReadStore.represents ReadStore.capture (bytes i.tail) t.values es)
              answer i.events ⦄ ⦄ ⦄ := by
  apply spec_mono (Standard.statement_hash i.st i.rows i.hints (input_cap i))
  rintro _ ⟨seed,rfl,hs⟩
  refine ⟨seed,rfl,hs,?_⟩
  step as ⟨n,hn⟩
  have count : n.val = i.s.signers.card := by
    have len := i.count
    rw [bytes_length] at len
    scalar_tac
  have size : (bytes i.hints).length / 80 = i.s.signers.card := by rw [i.count]; omega
  have eq : readFrom n.val (rootBytes seed) (bytes i.tail) = i.events := by
    rw [hs,Standard.contents,i.statement,i.roster,Input.events,readEvents,size,count]
    rfl
  exact ⟨count,eq ▸ read_exact n seed i.tail⟩

/-- Repackage the identically typed fields for the full binding translation. -/
def tape (x : v5.binding.Tape typed.Read) : RustBinding.Tape typed.Read :=
  ⟨x.values,x.tail⟩

def passes (second : TwoPass.Inputs → Slice U8 → Result (Option typed.Read)) :
    ReadStore.Passes where
  first := walk
  second := second

/-- The full binding with an arbitrary equations pass has the same initial read.
    No equation pass is invoked while constructing the tape. -/
theorem binding_eq (second : TwoPass.Inputs → Slice U8 → Result (Option typed.Read))
    (n : Usize) (seed : Root) (p : Slice U8) :
    (do let x ← read n seed p
        ok (x.map tape)) =
      RustBinding.read (ReadStore.ops (passes second)) n seed p := by
  simp only [read,v5.Native.Insts.Rust_walkKernelTapeRead.read,v5.binding.read,
    RustBinding.read,Aeneas.Std.bind_assoc]
  apply same_step
  rintro (_|value) <;> simp only [Aeneas.Std.bind_assoc,bind_ok,Option.map_none,Option.map_some]
  apply same_step
  intro v
  rfl

/-- Exactly the equation-pass obligation is left in the existing two-pass contract. -/
theorem remaining (second : TwoPass.Inputs → Slice U8 → Result (Option typed.Read)) :
    ReadStore.Corresponds (passes second) ReadStore.capture ↔
      ∀ i : Input, rosterDigest i.r = i.s.rosterRoot →
        second (TwoPass.input i) i.tail ⦃ out =>
          Reads (ReadStore.represents ReadStore.capture (bytes i.tail)) out
            (TwoPass.solve (TwoPass.input i) i.tail) ⦄ :=
  ⟨fun h => h.second,fun h => ⟨walk_checked,h⟩⟩

end Compact.Portable.NativeCaller
