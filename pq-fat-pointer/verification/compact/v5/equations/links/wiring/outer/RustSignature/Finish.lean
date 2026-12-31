module
public import RustSignature.Levels
@[expose] public section
namespace RustSignature
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup FlatProtocol FlatSpec
open Compact.Portable RustPilot
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 700000


def finish (b : State) (a : PK) (node : Idx) : Result State := do
  let x ← Std.Array.index_usize a 4#usize
  let t ← eval.fix b.sink node 14#usize x
  let y ← Std.Array.index_usize a 5#usize
  let v ← eval.fix t node 15#usize y
  massert (b.next = CALLS)
  ok {b with sink := v}

def checkCount (_ : Unit) (b : State) : Result State := do
  massert (b.next = CALLS)
  ok b

theorem tail_pair (a : PK) : (PathWords.limbs a).drop 4 =
    [(RustEval.get a ⟨4,by decide⟩).val,(RustEval.get a ⟨5,by decide⟩).val] := by
  have len : a.val.length = 6 := a.property
  rw [PathWords.limbs]
  apply List.ext_getElem
  · simp [len]
  · intro i hi hi'
    have hb : i < 2 := by simpa using hi'
    have hu : i = 0 ∨ i = 1 := by omega
    rcases hu with rfl|rfl <;> rw [List.getElem_drop,List.getElem_map] <;> rfl

theorem finish_ok (b : State) (a : PK) (node : Idx) :
    finish b a node = exec (DigestWindow.fill node.val 14 ((PathWords.limbs a).drop 4)) b checkCount := by
  simp only [finish,RustEval.ix _ 4#usize (by decide : (4#usize:Idx).val < (6#usize:Idx).val),
    RustEval.ix _ 5#usize (by decide : (5#usize:Idx).val < (6#usize:Idx).val),
    bind_ok,tail_pair,pair_exec,checkCount]
  rfl

theorem post {A B C : Type} (f : NativePlan.Flow A) (s : State) (k : A → State → Result B)
    (l : B → Result C) :
    Std.bind (exec f s k) l = exec f s (fun x b => Std.bind (k x b) l) := by
  simp only [exec,Std.bind_assoc]

theorem last (p : RustPaths.Path) (s : State) (node : Idx) (ht : U64) :
    (do let z ← Builder.signature_loop3 eval s p.messages node ht heights 0#usize
        finish z.1 p.pk z.2) =
    exec (forIn [8,8,14].zipIdx (node.val,ht.val) (DigestWindow.ascent p)) s
      (fun x b => exec (DigestWindow.fill x.1 14 ((PathWords.limbs p.pk).drop 4)) b checkCount) := by
  rw [loop3 _ _ _ _ _ _ _ _ climb rfl,post]
  simp only [postNode,bind_ok,finish_ok]
  congr 1
  funext x b
  unfold DigestWindow.fill DigestWindow.putOne NativePlan.fixWord
  simp only [idx_val]
end
end RustSignature
