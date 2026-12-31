module
public import RustSignature.Path
public import DigestWindow.Native
@[expose] public section
namespace RustSignature
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup FlatProtocol FlatSpec
open Compact.Portable RustPilot
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 700000

variable {A B C : Type}
def exec (f : NativePlan.Flow A) (b : State) (k : A → State → Result B) : Result B := do
  let x ← f.run (pass b)
  k x.1 (back x.2)

theorem seq (f : NativePlan.Flow A) (g : A → NativePlan.Flow C)
    (b : State) (k : C → State → Result B) :
    exec (f >>= g) b k = exec f b (fun x t => exec (g x) t k) := by
  simp only [exec,StateT.run_bind,bind_tc_eq,Std.bind_assoc]
  congr 1

theorem pure_exec (a : A) (b : State) (k : A → State → Result B) :
    exec (pure a) b k = k a b := by
  simp only [exec,StateT.run_pure,pure_tc_eq,bind_ok]
  rfl

theorem with_key (key : Key) (f : NativePlan.Flow A) (b : State) (k : A → State → Result B) :
    exec (NativePlan.withKey key f) b k = exec f {b with key} k := rfl

theorem idx_val (x : Idx) : NativePlan.idx x.val = x := by
  apply UScalar.eq_of_val_eq
  change (BitVec.ofNat System.Platform.numBits x.val).toNat = _
  rw [BitVec.toNat_ofNat,Nat.mod_eq_of_lt (show x.val < 2^System.Platform.numBits from x.hBounds)]

theorem word_val (x : U64) : NativePlan.word x.val = x :=
  UScalar.eq_of_val_eq (NativePlan.word_eq _ x.hBounds)

theorem call (addr len : Nat) (b : State) (k : Nat → State → Result B) :
    exec (NativePlan.call addr len) b k =
      (do let u ← b.call eval (NativePlan.word addr) (NativePlan.idx len)
          k u.1.val u.2) := by
  simp only [call_eq,exec,NativePlan.call,StateT.run,Std.bind_assoc,bind_ok]

theorem fix_word (i j v : Nat) (b : State) (k : Unit → State → Result B) :
    exec (NativePlan.fixWord i j v) b k =
      (do let t ← eval.fix b.sink (NativePlan.idx i) (NativePlan.idx j) (NativePlan.word v)
          k () {b with sink := t}) := by
  simp only [exec,NativePlan.fixWord,StateT.run,Std.bind_assoc,bind_ok];rfl

theorem copy (i j prev : Nat) (b : State) (k : Unit → State → Result B) :
    exec (NativePlan.copy4 i j prev) b k =
      (do let t ← eval.copy b.sink (NativePlan.idx i) (NativePlan.idx j)
            (NativePlan.idx prev) 4#usize
          k () {b with sink := t}) := by
  simp only [exec,NativePlan.copy4,StateT.run,Std.bind_assoc,bind_ok];rfl

theorem path (prev index base : Nat) (b : State) (k : Nat → State → Result B) :
    exec (NativePlan.path prev index base) b k =
      (do let t ← Builder.path eval b (NativePlan.idx prev) (NativePlan.word index)
            (NativePlan.word base) 11#u32 11#u32
          k t.1.val t.2) := by
  rw [Builder.path,path_loop 11 _ _ _ _ _ _ _ (by decide) (by decide)]
  simp only [exec,NativePlan.path,StateT.run,Std.bind_assoc,bind_ok];rfl
end
end RustSignature
