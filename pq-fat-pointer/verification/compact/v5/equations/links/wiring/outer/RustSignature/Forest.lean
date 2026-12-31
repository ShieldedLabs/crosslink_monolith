module
public import RustSignature.Roots
public import RustSignature.Front
@[expose] public section
namespace RustSignature
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup FlatProtocol FlatSpec
open Compact.Portable RustPilot
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 700000


variable {A : Type}
theorem load (x : Result U64) (b : State) (k : Nat → State → Result A) :
    exec (DigestWindow.load x) b k = (do let v ← x; k v.val b) := by
  simp only [exec,DigestWindow.load,StateT.run,Std.bind_assoc,bind_ok];rfl

theorem loop2 (b : State) (d : Key) (ht : U64) (rs : Roots) (t : Idx) (m : Nat)
    (h : t.val + m = 16) (k : PlanCost.Nodes → State → Result A) :
    (do let z ← Builder.signature_loop2 eval b d ht rs t
        k (seen z.2 16) z.1) =
      exec (forIn (List.range' t.val m) (seen rs t.val)
        (DigestWindow.root ⟨d⟩ ht.val)) b k := by
  induction m generalizing b rs t with
  | zero =>
    have ge : ¬t < 16#usize := by change ¬t.val < 16;omega
    rw [Builder.signature_loop2,lift,bind_ok,length,ite_eq_right ge,bind_ok,
      List.range'_zero,List.forIn_nil,pure_exec,show t.val = 16 by omega]
  | succ m ih =>
    have small : t.val < 16 := by omega
    have lt : t < 16#usize := small
    obtain ⟨u,hu,uv⟩ := plus_one t small
    rw [Builder.signature_loop2,lift,bind_ok,length,ite_eq_left lt,List.range'_succ,
      List.forIn_cons]
    have i16 : NativePlan.idx 16 = 16#usize := idx_val 16#usize
    have s5 : 5#u64 <<< 54#i32 = ok (NativePlan.word (5 <<< 54)) := rfl
    have s6 : 6#u64 <<< 54#i32 = ok (NativePlan.word (6 <<< 54)) := rfl
    have h15 : ht <<< 15#i32 = ok (NativePlan.word (ht.val <<< 15)) :=
      shift _ _ (by decide) (by decide)
    have h19 : ht <<< 19#i32 = ok (NativePlan.word (ht.val <<< 19)) :=
      shift _ _ (by decide) (by decide)
    have h11 : UScalar.cast .U64 t <<< 11#i32 = ok (NativePlan.word (t.val <<< 11)) := by
      rw [shift _ _ (by decide) (by decide),cast_idx _ small];rfl
    have t15 : UScalar.cast .U64 t <<< 15#i32 = ok (NativePlan.word (t.val <<< 15)) := by
      rw [shift _ _ (by decide) (by decide),cast_idx _ small];rfl
    simp only [DigestWindow.root,idx_val,seq,load,call,path,pure_exec,
      DigestWindow.leaf,Std.bind_assoc,lift,bind_ok,s5,s6,h15,h19,h11,t15,union,i16]
    repeat (refine same rfl ?_; intro)
    simp only [←union,word_val]
    refine same rfl ?_
    rintro ⟨atIdx,s⟩
    erw [Std.bind_assoc]
    refine same rfl ?_
    rintro ⟨node,s1⟩
    obtain ⟨a,ha,hv⟩ := update rs t node small
    dsimp only
    erw [Std.bind_assoc,ha,bind_ok,Std.bind_assoc,hu,bind_ok]
    rw [ih _ _ u (by omega),uv,hv]
end
end RustSignature
