module
public import NativeWire.Worker
@[expose] public section
namespace NativeWire
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup FlatProtocol FlatSpec
open Compact.Portable RustPilot RustLinksTape RustEval.Window FatPointer.Wiring
open RustPackDot (value)
open scoped FlatTranspose
noncomputable section
set_option maxRecDepth 2048

abbrev Coefficients := Std.Array F 18#usize
abbrev Reply := core.result.Result (F × Coefficients) ops.VerifierError

def values (w : Coefficients) := Vector.ofFn (fun j : Fin 18 => value (RustEval.get w j))

def decode : Reply → Option (Nat × Vector Nat 18)
  | .Err _ => none
  | .Ok (bias,w) => some (value bias,values w)

def pack (x : Amount) : F × Coefficients :=
  (RustWide.ofE x.1,Std.Array.from (List.ofFn (fun j : Col => RustWide.ofE (x.2 j)))
    (by rw [List.length_ofFn];rfl))

def reply : Option Amount → Reply
  | none => .Err 1#u8
  | some x => .Ok (pack x)

theorem decode_reply (x : Option Amount) :
    decode (reply x) = x.map Lookup.encode := by
  cases x with
  | none => rfl
  | some x =>
    simp only [decode,reply,pack,values,Lookup.encode,Option.map_some,RustEval.get,
      Std.Array.from_val,List.getElem_ofFn]
    rfl

theorem values_list (w : Coefficients) :
    (values w).toList = w.val.map value := by
  have hl : w.val.length = 18 := w.property
  apply List.ext_getElem
  · simp [hl]
  · intro j h1 h2
    simp [values,RustEval.get]

def evaluate (m : Machine) (ctx : Ctx) (selector columns reversed : Point) : Result Reply := do
  let random ← prepare selector
  let eq ← prepare reversed
  let sums ← gather (work m random eq (LinkRun.asColumns (point columns))) (jobs ctx)
  ok (reply sums)

theorem closure (m : Machine) (ctx : Ctx) (selector columns reversed : Point)
    (hs : selector.val.length ≤ 20) (hp : reversed.val.length ≤ 20)
    (total : ∀ s ∈ jobs ctx, ∃ v, NativePlan.dispatch m (elems selector) (elems reversed)
      (LinkRun.asColumns (point columns)) s = ok v) :
    ∃ out, evaluate m ctx selector columns reversed = ok out ∧
      decode out = NativePlan.evaluate m (jobs ctx) (point selector) (point columns)
        (point reversed) := by
  have hw : work m (expected (elems selector)) (expected (elems reversed))
      (LinkRun.asColumns (point columns)) = NativePlan.dispatch m (elems selector)
      (elems reversed) (LinkRun.asColumns (point columns)) := by
    funext s;exact work_ok ..
  unfold evaluate
  rw [prepare_ok selector hs,bind_ok,prepare_ok reversed hp,bind_ok,hw,gather_ok _ _ total,bind_ok]
  exact ⟨_,rfl,decode_reply _⟩
end
end NativeWire
