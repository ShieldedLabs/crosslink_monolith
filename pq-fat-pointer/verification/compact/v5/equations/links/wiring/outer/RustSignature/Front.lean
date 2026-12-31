module
public import RustSignature.Slice
@[expose] public section
namespace RustSignature
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup FlatProtocol FlatSpec
open Compact.Portable RustPilot
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 700000


abbrev Messages := Vec 3#usize (Vec 2#usize U64)
abbrev PK := Vec 6#usize U64
variable {A : Type}

def prefixBody (self2 : State) (msg : Idx) (a : PK) (a1 : Key) (a2 : Messages)
    (k : State → PK → Key → Messages → Result A) : Result A := do
  let a3 ← sliceKey a
  let i ← 1#u64 <<< 54#i32
  let (salt, self3) ← Builder.call eval { self2 with key := a3 } i 32#usize
  let (inner, self4) ← Builder.call eval self3 0#u64 32#usize
  let t ← eval.copy self4.sink inner 0#usize salt 4#usize
  let t1 ← eval.copy t inner 4#usize msg 4#usize
  let i1 ← 2#u64 <<< 54#i32
  let (digest, self5) ← Builder.call eval { self4 with sink := t1 } i1 32#usize
  let t2 ← eval.copy self5.sink digest 4#usize inner 4#usize
  let t3 ← Builder.signature_loop1 eval t2 a1 digest 0#usize
  k {self5 with sink := t3} a a1 a2

def front (b : State) (p : Path) (k : State → PK → Key → Messages → Result A) := do
  let (msg, self1) ← Builder.call eval b 0#u64 48#usize
  let (self2, a, a1, a2) ← Builder.signature_loop0 eval self1 p msg 0#usize
  prefixBody self2 msg a a1 a2 k

theorem same {C : Type} {x y : Result C} {k l : C → Result A}
    (e : x = y) (h : ∀ z, k z = l z) : Std.bind x k = Std.bind y l := by
  rw [e,funext h]

theorem front_eq (b : State) (p : RustPaths.Path) (k : State → PK → Key → Messages → Result A) :
    front b (project p) k =
      exec (DigestWindow.front p) b (fun _ s => k s p.pk p.digest p.messages) := by
  have i48 : NativePlan.idx 48 = 48#usize := idx_val 48#usize
  have i32 : NativePlan.idx 32 = 32#usize := idx_val 32#usize
  have i4 : NativePlan.idx 4 = 4#usize := idx_val 4#usize
  have i0 : NativePlan.idx 0 = 0#usize := idx_val 0#usize
  rw [front,DigestWindow.front,seq,call,i48]
  apply same; · rfl
  intro u;rcases u with ⟨msg,s⟩
  dsimp only
  refine (loop0k s (project p) msg 0#usize 6 (by decide)
    (fun t pk d ms => prefixBody t msg pk d ms k)).symm.trans ?_
  rw [seq,whole]
  have len : (PathWords.limbs p.pk).length = 6 := by rw [PathWords.limbs,List.length_map,p.pk.property];rfl
  rw [len]
  congr 1
  funext x t
  simp only [project,prefixBody,sliceKey_eq,bind_ok,with_key,seq,call,copy,idx_val,i32,i4,i0]
  have hx : 1#u64 <<< 54#i32 = ok (NativePlan.word (1 <<< 54)) := rfl
  have hy : 2#u64 <<< 54#i32 = ok (NativePlan.word (2 <<< 54)) := rfl
  rw [hx,bind_ok]
  apply same; · rfl
  intro v;rcases v with ⟨salt,s1⟩
  apply same; · rfl
  intro v;rcases v with ⟨inner,s2⟩
  apply same; · rfl
  intro t1
  apply same; · rfl
  intro t2
  erw [hy,bind_ok]
  apply same; · rfl
  intro v;rcases v with ⟨dig,s3⟩
  apply same; · rfl
  intro t3
  have dl : (PathWords.limbs p.digest).length = 4 := by rw [PathWords.limbs,List.length_map,p.digest.property];rfl
  rw [whole,dl]
  exact (loop1 {s3 with sink := t3} p.digest dig 0#usize 4 (by decide)
    (fun _ z => k z p.pk p.digest p.messages)).symm
end
end RustSignature
