module
public import RustSignature.Front
@[expose] public section
namespace RustSignature
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup FlatProtocol FlatSpec
open Compact.Portable RustPilot
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 700000


variable {A : Type}

def top (s : State) (digits : ChainStep.Digits) (base qbase tbase leaf : U64)
    (height : U32) (k : Idx → State → Result A) := do
  let (heads,s1) ← Builder.chains eval s digits base
  let (s2,_) ← lift (Std.Array.to_slice_mut heads)
  let (node,s3,_) ← Builder.quad eval s1 s2 qbase 4#u32
  let (node2,s4) ← Builder.path eval s3 node leaf tbase 14#u32 height
  k node2 s4

theorem top_eq (s : State) (ds : ChainStep.Digits) (base qbase tbase leaf : U64)
    (height : U32) (hh : height.val < 16) (k : Idx → State → Result A) :
    top s ds base qbase tbase leaf height k =
      (do let z ← ChainStep.upper (NativePlan.chainBuilder (pass s)) ds base qbase tbase leaf height
          k z.1 (pathBack z.2)) := by
  simp only [top,Builder.chains,ChainStep.upper,bind_tc_eq,Std.bind_assoc]
  refine same rfl ?_
  rintro ⟨heads,u⟩
  erw [bind_ok]
  dsimp only
  simp only [lift,bind_ok,Builder.quad,Std.bind_assoc]
  refine same rfl ?_
  rintro ⟨node,t,v⟩
  erw [bind_ok]
  dsimp only
  rw [Builder.path,path_loop height.val _ _ _ _ _ _ _ (by change 0+_ = _;omega) hh,
    Std.bind_assoc]
  refine same rfl ?_
  rintro ⟨x,y⟩
  rw [bind_ok]

theorem upper (s : State) (ds : ChainStep.Digits) (l rem leaf : Nat)
    (height : U32) (hh : height.val < 16) (k : Nat → State → Result A) :
    exec (NativePlan.upper ds l rem leaf height.val) s k =
      top s ds (NativePlan.word (9 <<< 54 ||| l <<< 44 ||| rem <<< 22 ||| leaf <<< 8))
        (NativePlan.word (10 <<< 54 ||| l <<< 42 ||| rem <<< 20 ||| leaf <<< 6))
        (NativePlan.word (11 <<< 54 ||| l <<< 40 ||| rem <<< 18))
        (NativePlan.word leaf) height (fun i t => k i.val t) := by
  have hv : PathStep.number height.val = height :=
    UScalar.eq_of_val_eq (PathStep.number_eq _ hh)
  rw [top_eq _ _ _ _ _ _ _ hh]
  simp only [exec,NativePlan.upper,StateT.run,hv,Std.bind_assoc,bind_ok]
  rfl
end
end RustSignature
