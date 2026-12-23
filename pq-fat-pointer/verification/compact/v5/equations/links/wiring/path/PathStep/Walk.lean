module
public import PathStep.Step
@[expose] public section
namespace PathStep
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup RustCall FlatProtocol
noncomputable section

def remaining (key : FlatSpec.Bytes) (prev index base shift h n : Nat) :
    Algebra.Build Nat := do
  let last ← forIn (List.range' (h+1) n) prev (fun step node => do
    let i ← Algebra.call key (base + step*2^shift + (index >>> step)) 32
    Algebra.copy i (if index.testBit (step-1) then 6 else 4) 2 node
    return .yield i)
  return last

theorem path_eq (key : FlatSpec.Bytes) (prev index base shift n : Nat) :
    Algebra.path key prev index base shift n = remaining key prev index base shift 0 n := by
  simp only [Algebra.path,remaining,_root_.Std.Legacy.Range.forIn_eq_forIn_range',
    _root_.Std.Legacy.Range.size]
  simp

theorem remaining_cons (key : FlatSpec.Bytes) (prev index base shift h n : Nat)
    (p : Algebra.Plan) :
    (remaining key prev index base shift h (n+1)).run p =
      let z := (layer key prev (if index.testBit h then 6 else 4)
        (base + (h+1)*2^shift + (index >>> (h+1)))).run p
      (remaining key z.1 index base shift (h+1) n).run z.2 := by
  simp only [remaining,List.range'_succ,List.forIn_cons,Nat.add_sub_cancel]
  rfl

def number (j : Nat) : U32 := ⟨BitVec.ofNat 32 j⟩

theorem number_eq (j : Nat) (hj : j < 16) : (number j).val = j := by
  change (BitVec.ofNat 32 j).toNat = _
  rw [BitVec.toNat_ofNat,Nat.mod_eq_of_lt (by omega)]

/-- The ascending inclusive range is modeled by the ordinary counted loop.
The body of every iteration is the Aeneas projection. -/
def walk (b : Builder Evaluation) (prev : Idx) (index base : U64)
    (shift : U32) (h : Nat) : Nat → Result (Idx × Builder Evaluation)
  | 0 => ok (prev,b)
  | n+1 => do
    let z ← root eval b prev index base shift (number (h+1))
    walk z.2 z.1.1 z.1.2 base shift (h+1) n
end
end PathStep
