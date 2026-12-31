module
public import WordDigits.Plan
public import NativeWire.Checked
@[expose] public section
namespace WordDigits
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup FlatProtocol FlatSpec
open Compact.Portable RustPilot RustEval.Window RustLinksTape FatPointer.Wiring
open scoped FlatTranspose
open NativeWire (Ctx Point Prepared Reply Output)
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 550000

theorem key_words (bs : Bytes) :
    PathWords.limbs (NativePlan.keyOf bs) = PathWords.digestWords bs := by
  rw [PathWords.limbs,NativePlan.keyOf,Std.Array.from_val]
  simp only [List.ofFn_succ,List.ofFn_zero,List.map_cons,List.map_nil,
    NativePlan.word_eq _ (NativePlan.low_bound _),PathWords.digestWords]
  rfl

theorem key_ok (ctx : Ctx) (i : Input) (h : NativeInstance.Matches ctx i) :
    NativePlan.keyOf (NativeWire.identity ctx) = ctx.key := by
  have eq : PathWords.limbs (NativePlan.keyOf (NativeWire.identity ctx)) = PathWords.limbs ctx.key := by
    rw [key_words,NativeWire.identity_ok ctx i h,h.key]
  rw [Std.Array.eq_iff]
  exact List.map_injective_iff.mpr (fun _ _ hv => UScalar.eq_of_val_eq hv) eq

abbrev Job := RustPaths.Path × Nat
def args (ctx : Ctx) (a : Job) : NativePlan.Input :=
  ⟨NativeWire.identity ctx,(recovered a.1).1,(recovered a.1).2,a.2⟩

theorem order (ctx : Ctx) : ctx.paths.val.zipIdx.map (args ctx) = NativeWire.jobs ctx := by
  have aux (xs : List RustPaths.Path) (k : Nat) :
      (xs.zipIdx k).map (args ctx) =
        (((xs.map PathVector.project).map PathReader.recover).zipIdx k).map fun a =>
          (⟨NativeWire.identity ctx,a.1.1,a.1.2,a.2⟩ : NativePlan.Input) := by
    induction xs generalizing k with
    | nil => rfl
    | cons x xs ih =>
      simp only [List.zipIdx_cons,List.map_cons,ih]
      rfl
  exact aux _ 0

def build (ctx : Ctx) (p : RustPaths.Path) (r e d : Grid) : Result Evaluation := do
  let t ← (script p).run ⟨RustEval.initial r e d (NativePlan.keyOf (recovered p).1),ctx.key,0#usize⟩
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
    work m ctx random eq c a = NativeWire.work m random eq c (args ctx a) := by
  simp only [work,build,NativeWire.work,NativePlan.build,NativePlan.initialState,args,
    script_ok _ (admitted ctx i h _ ha),key_ok ctx i h]

def gather (run : Job → Result Output) : List Job → Result (Option Amount)
  | [] => ok (some 0)
  | x::xs => do
    let v ← run x
    match v with
    | none => ok none
    | some z =>
      let rest ← gather run xs
      ok (Lookup.combine (some (LinkRun.recover z)) rest)

theorem gather_ok (m : Machine) (ctx : Ctx) (i : Input) (h : NativeInstance.Matches ctx i)
    (random eq : Prepared) (c : Col → E) :
    gather (work m ctx random eq c) ctx.paths.val.zipIdx =
      NativeWire.gather (NativeWire.work m random eq c) (NativeWire.jobs ctx) := by
  rw [←order ctx]
  have aux (as' : List Job) (mem : ∀ a ∈ as',a.1 ∈ ctx.paths.val) :
      gather (work m ctx random eq c) as' =
      NativeWire.gather (NativeWire.work m random eq c) (as'.map (args ctx)) := by
    induction as' with
    | nil => rfl
    | cons a as' ih =>
      simp only [List.map_cons,gather,NativeWire.gather,
        worker m ctx i h random eq c a (mem a (by simp)),
        ih (fun a ha => mem a (by simp [ha]))]
      rfl
  exact aux _ (fun a ha => by simpa using List.mem_map_of_mem (f := Prod.fst) ha)

def evaluate (m : Machine) (ctx : Ctx) (selector columns reversed : Point) : Result Reply := do
  let random ← NativeWire.prepare selector
  let eq ← NativeWire.prepare reversed
  let sums ← gather (work m ctx random eq (LinkRun.asColumns (NativeWire.point columns))) ctx.paths.val.zipIdx
  ok (NativeWire.reply sums)

theorem evaluate_eq (m : Machine) (ctx : Ctx) (i : Input) (h : NativeInstance.Matches ctx i)
    (selector columns reversed : Point) :
    evaluate m ctx selector columns reversed = NativeWire.evaluate m ctx selector columns reversed := by
  simp only [evaluate,NativeWire.evaluate,gather_ok m ctx i h]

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
  exact NativeWire.checked m host ctx i h selector columns reversed hs hc hp
end
end WordDigits
