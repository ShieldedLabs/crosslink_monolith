module
public import DigestWindow.Signature
public import NativeWire.Checked
@[expose] public section
namespace DigestWindow
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup FlatProtocol FlatSpec
open Compact.Portable RustPilot RustEval.Window RustLinksTape FatPointer.Wiring
open scoped FlatTranspose
open NativeWire (Ctx Point Prepared Reply Output)
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 550000

open WordDigits (Job)

def build (ctx : Ctx) (p : RustPaths.Path) (r e d : Grid) : Result Evaluation := do
  let t ← (signature p).run ⟨RustEval.initial r e d (key p),ctx.key,0#usize⟩
  if t.2.next.val = 561 then ok t.2.sink else fail .panic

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
    work m ctx random eq c a = WordDigits.work m ctx random eq c a := by
  have valid := WordDigits.admitted ctx i h _ ha
  simp only [work,build,WordDigits.work,WordDigits.build,key_eq _ valid,signature_eq _ valid]

theorem gather_ext (f g : Job → Result Output) (jobs : List Job)
    (h : ∀ a ∈ jobs,f a = g a) :
    WordDigits.gather f jobs = WordDigits.gather g jobs := by
  induction jobs with
  | nil => rfl
  | cons a tail ih =>
    simp only [WordDigits.gather,h a (by simp),ih (fun x hx => h x (by simp [hx]))]

theorem gather_ok (m : Machine) (ctx : Ctx) (i : Input) (h : NativeInstance.Matches ctx i)
    (random eq : Prepared) (c : Col → E) :
    WordDigits.gather (work m ctx random eq c) ctx.paths.val.zipIdx =
      WordDigits.gather (WordDigits.work m ctx random eq c) ctx.paths.val.zipIdx := by
  apply gather_ext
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
    evaluate m ctx selector columns reversed = WordDigits.evaluate m ctx selector columns reversed := by
  simp only [evaluate,WordDigits.evaluate,gather_ok m ctx i h]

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
  exact WordDigits.checked m host ctx i h selector columns reversed hs hc hp
end
end DigestWindow
