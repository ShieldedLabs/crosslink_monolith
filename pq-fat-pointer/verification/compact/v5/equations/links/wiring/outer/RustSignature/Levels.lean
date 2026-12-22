module
public import RustSignature.Messages
public import RustSignature.Forest
@[expose] public section
namespace RustSignature
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup FlatProtocol FlatSpec
open Compact.Portable RustPilot
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 700000


def postNode (x : Nat × Nat) (s : State) := ok (s,NativePlan.idx x.1)

theorem loop3 (p : RustPaths.Path) (hs : Heights) (s : State) (node : Idx) (rem : U64)
    (l : Idx) (i : Nat) (xs : List (Nat × Nat)) (steps : Climb hs i xs) (lv : l.val = i) :
    Builder.signature_loop3 eval s p.messages node rem hs l =
      exec (forIn xs (node.val,rem.val) (DigestWindow.ascent p)) s postNode := by
  induction steps generalizing s node rem l with
  | done =>
    have ge : ¬l < 3#usize := by change ¬l.val < 3;omega
    rw [Builder.signature_loop3,lift,bind_ok,length,ite_eq_right ge,
      List.forIn_nil,pure_exec,postNode,idx_val]
  | @step i xs height hi he hh tail ih =>
    subst i
    obtain ⟨u,hu,uv⟩ := plus_one l (by omega)
    obtain ⟨pow,m,r,hp,hm,hr,mv,rv⟩ := mask rem height hh
    have hi' : l < 3#usize := hi
    have he' : Std.Array.index_usize hs l = ok height := (RustEval.ix hs l hi).trans (congrArg ok he)
    let leaf := rem &&& m
    have mv' : leaf.val = rem.val % 2^height.val := mv
    have s0 : 9#u64 <<< 54#i32 = ok (NativePlan.word (9 <<< 54)) := rfl
    have s1 : UScalar.cast .U64 l <<< 44#i32 = ok (NativePlan.word (l.val <<< 44)) := by
      rw [shift _ _ (by decide) (by decide),cast_idx _ (by omega)];rfl
    have s2 : r <<< 22#i32 = ok (NativePlan.word (r.val <<< 22)) :=
      shift _ _ (by decide) (by decide)
    have s3 : leaf <<< 8#i32 = ok (NativePlan.word (leaf.val <<< 8)) :=
      shift _ _ (by decide) (by decide)
    have s4 : 10#u64 <<< 54#i32 = ok (NativePlan.word (10 <<< 54)) := rfl
    have s5 : UScalar.cast .U64 l <<< 42#i32 = ok (NativePlan.word (l.val <<< 42)) := by
      rw [shift _ _ (by decide) (by decide),cast_idx _ (by omega)];rfl
    have s6 : r <<< 20#i32 = ok (NativePlan.word (r.val <<< 20)) :=
      shift _ _ (by decide) (by decide)
    have s7 : leaf <<< 6#i32 = ok (NativePlan.word (leaf.val <<< 6)) :=
      shift _ _ (by decide) (by decide)
    have s8 : 11#u64 <<< 54#i32 = ok (NativePlan.word (11 <<< 54)) := rfl
    have s9 : UScalar.cast .U64 l <<< 40#i32 = ok (NativePlan.word (l.val <<< 40)) := by
      rw [shift _ _ (by decide) (by decide),cast_idx _ (by omega)];rfl
    have s10 : r <<< 18#i32 = ok (NativePlan.word (r.val <<< 18)) :=
      shift _ _ (by decide) (by decide)
    unfold leaf at s3 s7
    rw [Builder.signature_loop3,lift,bind_ok,length,ite_eq_left hi',he',bind_ok,
      read_message _ _ hi,bind_ok,read_a,bind_ok,read_b,bind_ok,List.forIn_cons]
    simp only [DigestWindow.ascent,dite_eq_left hi,WordDigits.words,seq,pure_exec,
      pair_exec,digit _ _ hi,WordDigits.pair,crosslink_lean.digits,
      Std.bind_assoc,lift,bind_ok,hp,hm,hr,←mv',←rv,upper _ _ _ _ _ _ hh,
      word_val,top,hu,ih _ _ _ _ uv,s0,s1,s2,s3,s4,s5,s6,s7,s8,s9,s10,union]
    repeat (refine same rfl ?_;intro)
    simp only [bind_tc_eq,bind_ok]
    rfl
end
end RustSignature
