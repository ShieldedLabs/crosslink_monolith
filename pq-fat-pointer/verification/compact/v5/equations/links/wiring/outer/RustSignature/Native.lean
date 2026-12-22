module
public import RustSignature.Signature
public import NativeWire.Checked
@[expose] public section
namespace RustSignature
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup FlatProtocol FlatSpec
open Compact.Portable RustPilot RustEval.Window RustLinksTape FatPointer.Wiring
open scoped FlatTranspose
open NativeWire (Ctx Point Prepared Reply Output)
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 550000

open WordDigits (Job)

def build (ctx : Ctx) (p : RustPaths.Path) (r e d : Grid) : Result Evaluation := do
  let key ← sliceKey p.pk
  let t ← root eval ⟨RustEval.initial r e d key,ctx.key,0#usize⟩ (project p)
  ok t.sink

theorem build_eq (ctx : Ctx) (i : Input) (h : NativeInstance.Matches ctx i)
    (p : RustPaths.Path) (hp : p ∈ ctx.paths.val) (r e : Grid) :
    build ctx p r e (diag r e) = DigestWindow.build ctx p r e (diag r e) := by
  have valid := WordDigits.admitted ctx i h p hp
  let args := WordDigits.args ctx (p,0)
  obtain ⟨t,_,hs,hn,_⟩ := NativePlan.piece args r e
  simp only [args,WordDigits.args,NativePlan.initialState,WordDigits.key_ok ctx i h] at hs
  have he : t.next = CALLS := by
    apply UScalar.eq_of_val_eq
    rw [hn,CALLS];rfl
  rw [build,sliceKey_eq,bind_ok,signature]
  simp only [exec,pass,DigestWindow.build,DigestWindow.signature_eq _ valid,
    WordDigits.script_ok _ valid,DigestWindow.key_eq _ valid,hs,bind_ok,checkCount,
    back,hn,ite_true]
  erw [(massert_ok _).mpr he,bind_ok,bind_ok]

theorem to_diag (r e : List E) :
    toGrid ((List.range' 0 561).map (fun i => r[i]?.getD zero * e[i]?.getD zero)) =
      diag (toGrid r) (toGrid e) := by
  unfold diag toGrid
  apply congrArg Lookup.make
  funext i
  have h : i.val < (List.range' 0 561).length := by simp [i.isLt]
  rw [List.getElem?_map,List.getElem?_eq_getElem h,List.getElem_range',Option.map_some,
    Option.getD_some,Nat.zero_add,Nat.one_mul,read_make,read_make]

def work (m : Machine) (ctx : Ctx) (random eq : Prepared) (c : Col → E)
    (a : Job) : Result Output := do
  let rs ← NativeWire.read m.toBackend random (561*a.2) 561
  let es ← NativeWire.read m.toBackend eq (561*a.2) 561
  let ds ← chunks m.toBackend (fun i => rs[i]?.getD zero)
    (fun i => es[i]?.getD zero) 0 561
  let t ← build ctx a.1 (toGrid rs) (toGrid es) (toGrid ds)
  inspect m t c

theorem worker (m : Machine) (ctx : Ctx) (i : Input) (h : NativeInstance.Matches ctx i)
    (random eq : Prepared) (c : Col → E) (a : Job) (ha : a.1 ∈ ctx.paths.val) :
    work m ctx random eq c a = DigestWindow.work m ctx random eq c a := by
  simp only [work,DigestWindow.work,chunks_eq,bind_ok,to_diag,build_eq ctx i h a.1 ha]

theorem gather_ok (m : Machine) (ctx : Ctx) (i : Input) (h : NativeInstance.Matches ctx i)
    (random eq : Prepared) (c : Col → E) :
    WordDigits.gather (work m ctx random eq c) ctx.paths.val.zipIdx =
      WordDigits.gather (DigestWindow.work m ctx random eq c) ctx.paths.val.zipIdx := by
  apply DigestWindow.gather_ext
  intro a ha
  apply worker m ctx i h random eq c a
  simpa using List.mem_map_of_mem (f := Prod.fst) ha

def evaluate (m : Machine) (ctx : Ctx) (selector columns reversed : Point) : Result Reply := do
  let random ← NativeWire.prepare selector
  let eq ← NativeWire.prepare reversed
  let sums ← WordDigits.gather (work m ctx random eq (LinkRun.asColumns (NativeWire.point columns))) ctx.paths.val.zipIdx
  ok (NativeWire.reply sums)

theorem evaluate_eq (m : Machine) (ctx : Ctx) (i : Input) (h : NativeInstance.Matches ctx i)
    (selector columns reversed : Point) :
    evaluate m ctx selector columns reversed = DigestWindow.evaluate m ctx selector columns reversed := by
  simp only [evaluate,DigestWindow.evaluate,gather_ok m ctx i h]

theorem checked (m : Machine) (host : m = laptopX86 ∨ m = laptopApple)
    (ctx : Ctx) (i : Input) (h : NativeInstance.Matches ctx i)
    (selector columns reversed : Point)
    (hs : selector.val.length = (shape i.s.signers.card).logCalls)
    (hc : columns.val.length = 18)
    (hp : reversed.val.length = (shape i.s.signers.card).logCalls) :
    ∃ out, evaluate m ctx selector columns reversed = ok out ∧
      NativeWire.decode out = (PathLink.tables (PathVector.view ctx.paths)).links i.s i.r (bytes i.hints)
        (selector.val.map RustPackDot.value) (columns.val.map RustPackDot.value)
        (reversed.val.map RustPackDot.value) := by
  rw [evaluate_eq m ctx i h]
  exact DigestWindow.checked m host ctx i h selector columns reversed hs hc hp
end
end RustSignature
