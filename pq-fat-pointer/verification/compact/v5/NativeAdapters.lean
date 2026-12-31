module
public import RustAdapters.Funs

/-!
First-pass Rust callback adapters. The newtype in ood.rs contains one mutable
borrow. The specialized signature records its generated restoration function.
Each concrete method returns the updated transcript and identity restoration,
including the error branch. The proof uses the same transcript operations
as the earlier schedule theorem.
-/
@[expose] public section
namespace Compact.Portable.NativeAdapters
open Aeneas Aeneas.Std Result WP RustPilot ReaderNonce ReaderTranscript RustAdapters
open FlatSpec FlatProtocol FlatContract
set_option maxHeartbeats 1200000
set_option maxRecDepth 2000

private theorem same_step {A B : Type} {x : Result A} {f g : A → Result B}
    (k : ∀ a, f a = g a) : Aeneas.Std.bind x f = Aeneas.Std.bind x g := by
  rw [funext k]

abbrev opening := v5.ood.Reader.Insts.Rust_adaptersOodReaderVerifierError
abbrev initialReader := typed.State.Insts.Rust_adaptersV5IntroReaderVerifierError
abbrev outer :=
  typed.State.Insts.Rust_adaptersV5OuterReaderErrorDigestTupleUsizeUsizeUsizeUsizeUsizeBool

/-- Record the entire returned state, including the function closing the borrow. -/
def restored {A : Type} (r : Result (A × T)) : Result (A × T × (T → T)) := do
  let (x,u) ← r
  ok (x,u,id)

def restoredDraw (r : Result T) : Result (T × (T → T)) := do
  let u ← r
  ok (u,id)

theorem root_back (t : T) :
    v5.ood.Reader.Insts.Rust_adaptersOodReaderVerifierError.root t = restored (FrontReader.openingReader.root t) := by
  simp only [v5.ood.Reader.Insts.Rust_adaptersOodReaderVerifierError.root,
    FrontReader.openingReader,restored]
  apply same_step
  rintro ⟨(_|_),u⟩ <;> simp only [uncurry_apply_pair,core.result.Result.map,
    v5.ood.OodReaderReaderVerifierError.root.closure.Insts.CoreOpsFunctionFnOnceTupleDigestArrayU832.call_once,
    bind_tc_eq,bind_ok] <;> rfl

theorem draw_back (t : T) :
    v5.ood.Reader.Insts.Rust_adaptersOodReaderVerifierError.draw t = restoredDraw (FrontReader.openingReader.draw t) := by
  simp only [v5.ood.Reader.Insts.Rust_adaptersOodReaderVerifierError.draw,
    FrontReader.openingReader,restoredDraw,typed.State.sample,Aeneas.Std.bind_assoc]
  apply same_step
  rintro ⟨x,u⟩
  simp only [uncurry_apply_pair,bind_ok]
  rfl

theorem value_back (t : T) :
    v5.ood.Reader.Insts.Rust_adaptersOodReaderVerifierError.value t = restored (FrontReader.openingReader.value t) := by
  simp only [v5.ood.Reader.Insts.Rust_adaptersOodReaderVerifierError.value,
    FrontReader.openingReader,restored,typed.State.next_scalar,Aeneas.Std.bind_assoc]
  apply same_step
  rintro ⟨(_|_),u⟩ <;> simp only [uncurry_apply_pair,core.result.Result.map,
    v5.ood.OodReaderReaderVerifierError.value.closure.Insts.CoreOpsFunctionFnOnceTupleETuple.call_once,
    RustAdapters.convert,bind_tc_eq,bind_ok] <;> rfl

private theorem restore {A : Type} (r : Result (A × T)) :
    (do let (x,u,back) ← restored r
        ok (x,back u)) = r := by
  simp only [restored,Aeneas.Std.bind_assoc]
  conv => rhs; rw [← Aeneas.Std.bind_pure r]
  apply same_step
  rintro ⟨x,u⟩
  simp only [uncurry_apply_pair,bind_ok,id]

private theorem restore_draw (r : Result T) :
    (do let (u,back) ← restoredDraw r
        ok (back u)) = r := by
  simp only [restoredDraw,Aeneas.Std.bind_assoc,bind_ok,uncurry_apply_pair,id]
  exact Aeneas.Std.bind_pure r

theorem opening_reader : oodReader opening = FrontReader.openingReader := by
  simp only [oodReader,root_back,draw_back,value_back,restore,restore_draw]

theorem ood_read (t : T) (n : Usize) :
    v5.ood.read t n = RustRoster.read_ood FrontReader.openingReader t n := by
  simp only [v5.ood.read,read_ood,← show opening =
    v5.ood.Reader.Insts.Rust_adaptersOodReaderVerifierError from rfl,
    opening_reader,Aeneas.Std.bind_assoc]
  conv => rhs; rw [← Aeneas.Std.bind_pure (RustRoster.read_ood FrontReader.openingReader t n)]
  apply same_step
  rintro ⟨(_|_),u⟩ <;> simp only [uncurry_apply_pair,core.result.Result.map,
    P.Insts.CoreOpsFunctionFnOnceTupleArrayU832Digest.call_once,Digest.constructor,
    id,bind_tc_eq,bind_ok]

theorem intro_values :
    typed.State.Insts.Rust_adaptersV5IntroReaderVerifierError.values =
      FrontReader.introReader.values := by
  funext t n
  simp only [typed.State.Insts.Rust_adaptersV5IntroReaderVerifierError.values,
    typed.State.next_scalars,FrontReader.introReader,Aeneas.Std.bind_assoc]
  apply same_step
  rintro ⟨(_|_),u⟩ <;> simp only [uncurry_apply_pair,core.result.Result.map,
    v5.ReaderStateVerifierError.values.closure.Insts.CoreOpsFunctionFnOnceTupleVecETuple.call_once,
    RustAdapters.convert,bind_tc_eq,bind_ok]

theorem intro_draw :
    typed.State.Insts.Rust_adaptersV5IntroReaderVerifierError.sample_one =
      FrontReader.introReader.sample_one := by
  funext t
  simp only [typed.State.Insts.Rust_adaptersV5IntroReaderVerifierError.sample_one,
    typed.State.sample,FrontReader.introReader,FrontReader.openingReader,Aeneas.Std.bind_assoc]
  apply same_step
  rintro ⟨x,u⟩
  simp only [uncurry_apply_pair,bind_ok]

theorem intro_reader :
    introReader typed.State.Insts.Rust_adaptersV5IntroReaderVerifierError =
      FrontReader.introReader := by
  simp only [introReader,intro_draw,intro_values]

theorem sample_words :
    typed.State.Insts.Rust_adaptersV5GeometrySampler.sample_words =
      NativePositions.adapter.sample_words := by
  funext t
  simp only [typed.State.Insts.Rust_adaptersV5GeometrySampler.sample_words,
    typed.State.sample,NativePositions.adapter,Aeneas.Std.bind_assoc]
  apply same_step
  rintro ⟨x,u⟩
  simp only [uncurry_apply_pair,bind_ok,RustAdapters.scalar]

theorem sampler_eq :
    sampler typed.State.Insts.Rust_adaptersV5GeometrySampler = NativePositions.adapter := by
  simp only [sampler,sample_words]

abbrev hooks := ReaderOpening.hooks RustWalk.CallerError.Verification
  (fun _ => RustWalk.CallerError.Other)

theorem positions (t : T) (d n : Usize) :
    v5.positions t d n = (NativeHandoff.reader hooks).positions t d n := by
  simp only [v5.positions,v5.geometry.positions,sampler_eq,NativeHandoff.reader,
    NativeHandoff.carry,Aeneas.Std.bind_assoc]
  apply same_step
  rintro ⟨(x | (_ | _)),u⟩ <;>
    simp only [uncurry_apply_pair,core.result.Result.map_err,positionError,typed.other,
      v5.positions.closure.Insts.CoreOpsFunctionFnOnceTuplePositionErrorError.call_once,
      hooks,ReaderOpening.hooks,bind_tc_eq,bind_ok]

local macro "on_reply" : tactic => `(tactic|
  (apply same_step
   rintro ⟨(_|_),u⟩ <;>
     simp only [uncurry_apply_pair,core.result.Result.Insts.CoreOpsTry.branch,
       core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual,
       typed.Error.Insts.CoreConvertFromVerifierError.from,hooks,ReaderOpening.hooks,
       bind_tc_eq,bind_ok]))

theorem rounds :
    typed.State.Insts.Rust_adaptersV5PhaseReaderErrorDigestVecU64.rounds =
      (NativeHandoff.reader hooks).rounds := by
  funext t n w
  simp only [typed.State.Insts.Rust_adaptersV5PhaseReaderErrorDigestVecU64.rounds,
    v5.intro.rounds,intro_reader,NativeHandoff.reader,NativeHandoff.carry]
  on_reply

theorem values :
    typed.State.Insts.Rust_adaptersV5PhaseReaderErrorDigestVecU64.values =
      (NativeHandoff.reader hooks).values := by
  funext t n
  simp only [typed.State.Insts.Rust_adaptersV5PhaseReaderErrorDigestVecU64.values,
    intro_values,NativeHandoff.reader,NativeHandoff.carry]
  on_reply

theorem block :
    typed.State.Insts.Rust_adaptersV5PhaseReaderErrorDigestVecU64.block =
      (NativeHandoff.reader hooks).block := by
  funext t n
  simp only [typed.State.Insts.Rust_adaptersV5PhaseReaderErrorDigestVecU64.block,
    ood_read,NativeHandoff.reader,NativeHandoff.carry]
  on_reply

theorem nonce :
    typed.State.Insts.Rust_adaptersV5PhaseReaderErrorDigestVecU64.nonce =
      (NativeHandoff.reader hooks).nonce := by
  funext t n
  simp only [typed.State.Insts.Rust_adaptersV5PhaseReaderErrorDigestVecU64.nonce,
    NativeHandoff.reader,NativeHandoff.carry]
  on_reply

theorem phase_positions :
    typed.State.Insts.Rust_adaptersV5PhaseReaderErrorDigestVecU64.positions =
      (NativeHandoff.reader hooks).positions := by
  funext t d n
  exact positions t d n

theorem draw_one :
    typed.State.Insts.Rust_adaptersV5PhaseReaderErrorDigestVecU64.draw_one =
      (NativeHandoff.reader hooks).draw_one := by
  funext t
  simp only [typed.State.Insts.Rust_adaptersV5PhaseReaderErrorDigestVecU64.draw_one,
    v5.intro.draw,intro_reader,NativeHandoff.reader]

theorem open_rows :
    typed.State.Insts.Rust_adaptersV5PhaseReaderErrorDigestVecU64.open =
      (NativeHandoff.reader hooks).«open» := by
  funext t root d qs w p
  simp only [typed.State.Insts.Rust_adaptersV5PhaseReaderErrorDigestVecU64.open,
    NativeHandoff.reader,hooks,ReaderOpening.hooks]
  on_reply

theorem phase_reader :
    phaseReader typed.State.Insts.Rust_adaptersV5PhaseReaderErrorDigestVecU64 =
      NativeHandoff.reader hooks := by
  simp only [phaseReader,rounds,values,block,nonce,phase_positions,draw_one,open_rows]

abbrev target := NativeOuter.adapter hooks RustWalk.CallerError.Other

theorem schedule :
    typed.State.Insts.Rust_adaptersV5OuterReaderErrorDigestTupleUsizeUsizeUsizeUsizeUsizeBool.schedule =
      target.schedule := by
  funext t mu lanes i len n
  simp only [typed.State.Insts.Rust_adaptersV5OuterReaderErrorDigestTupleUsizeUsizeUsizeUsizeUsizeBool.schedule,
    target,NativeOuter.adapter]
  apply same_step
  rintro (_|_) <;> simp only [RustAdapters.core.option.Option.ok_or_else,
    v5.ReaderStateErrorDigestTupleUsizeUsizeUsizeUsizeUsizeBool.schedule.closure.Insts.CoreOpsFunctionFnOnceTupleError.call_once,
    typed.other,bind_ok]

theorem dispatch_phase :
    typed.State.Insts.Rust_adaptersV5OuterReaderErrorDigestTupleUsizeUsizeUsizeUsizeUsizeBool.phase =
      target.phase := by
  funext t root s n
  simp only [typed.State.Insts.Rust_adaptersV5OuterReaderErrorDigestTupleUsizeUsizeUsizeUsizeUsizeBool.phase,
    v5.phase.run,phase_reader,target,NativeOuter.adapter]

theorem outer_reader : outerReader outer = target := by
  simp only [outerReader,schedule,dispatch_phase]

end Compact.Portable.NativeAdapters
