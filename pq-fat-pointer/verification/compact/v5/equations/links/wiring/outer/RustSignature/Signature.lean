module
public import RustSignature.Finish
@[expose] public section
namespace RustSignature
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup FlatProtocol FlatSpec
open Compact.Portable RustPilot
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 700000


def rest (a : PK) (a2 : Messages) (ht : U64) (self6 : State) (roots1 : Roots) : Result State := do
  let (s1, _) ← lift (Std.Array.to_slice_mut roots1)
  let i9 ← 7#u64 <<< 54#i32
  let i10 ← ht <<< 4#i32
  let i11 ← lift (i9 ||| i10)
  let (node, self7, _) ← Builder.quad eval self6 s1 i11 2#u32
  let (self8, node1) ← Builder.signature_loop3 eval self7 a2 node ht heights 0#usize
  finish self8 a node1

def after (s : State) (a : PK) (a1 : Key) (a2 : Messages) : Result State := do
  let ht ← DigestWindow.tree ⟨a1⟩
  let roots := Std.Array.repeat 16#usize none
  let (self6, roots1) ← Builder.signature_loop2 eval s a1 ht roots 0#usize
  rest a a2 ht self6 roots1

theorem split_controller (b : State) (p : Path) :
    Builder.signature eval b p = front b p after := by
  simp only [Builder.signature,front,prefixBody,sliceKey,after,DigestWindow.tree,
    rest,heights,finish,bind_tc_eq,Std.bind_assoc,lift,bind_ok]
  rfl

def tail (p : RustPaths.Path) (ht : Nat) (roots : PlanCost.Nodes) (b : State) :=
  exec (NativePlan.crown ht roots) b fun node s =>
    exec (forIn [8,8,14].zipIdx (node,ht) (DigestWindow.ascent p)) s fun x t =>
      exec (DigestWindow.fill x.1 14 ((PathWords.limbs p.pk).drop 4)) t checkCount

theorem rest_eq (p : RustPaths.Path) (ht : U64) (b : State) (rs : Roots) :
    rest p.pk p.messages ht b rs = tail p ht.val (seen rs 16) b := by
  have s7 : 7#u64 <<< 54#i32 = ok (NativePlan.word (7 <<< 54)) := rfl
  have h4 : ht <<< 4#i32 = ok (NativePlan.word (ht.val <<< 4)) :=
    shift _ _ (by decide) (by decide)
  simp only [rest,lift,bind_ok,s7,h4,union,tail,crown]
  refine same rfl ?_
  rintro ⟨i,s,buf⟩
  exact last p s i ht

theorem signature (b : State) (p : RustPaths.Path) :
    root eval b (project p) = exec (DigestWindow.signature p) b checkCount := by
  rw [root,split_controller,front_eq,DigestWindow.signature,seq]
  congr 1
  funext u v
  simp only [after,seq,load,DigestWindow.path]
  refine same rfl ?_
  intro ht
  refine Eq.trans ?_ (loop2 v p.digest ht (Std.Array.repeat 16#usize none) 0#usize 16
    (by decide) (tail p ht.val))
  refine same rfl ?_
  rintro ⟨s,rs⟩
  exact rest_eq p ht s rs
end
end RustSignature
