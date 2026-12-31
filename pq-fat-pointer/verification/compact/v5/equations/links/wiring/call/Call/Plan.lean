module
public import Call.Bridge
public import Mathlib.Tactic.IntervalCases
@[expose] public section
namespace RustCall
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup FlatProtocol FlatProtocol.Algebra
noncomputable section
set_option maxRecDepth 2048

def keyRules (i : Nat) (key : FlatSpec.Bytes) (xs : List Assignment) :=
  ⟨i,3,.literal (low 8 (key.drop 24))⟩ ::
  ⟨i,2,.literal (low 8 (key.drop 16))⟩ ::
  ⟨i,1,.literal (low 8 (key.drop 8))⟩ ::
  ⟨i,0,.literal (low 8 (key.drop 0))⟩ :: xs

def suffixRules (i j : Nat) (xs : List Assignment) :=
  ((List.range' j (12-j)).reverse.map (fun a => (⟨i,a,.literal 0⟩ : Assignment))) ++ xs

def callWith (key : FlatSpec.Bytes) (counter len start : Nat) : Build Nat := do
  let i := (← MonadState.get).count
  modify fun u => {u with count := i+1}
  if i != 2 then Algebra.fix i 0 4 key
  for j in [start:12] do assign i j (.literal 0)
  assign i 12 (.literal counter)
  assign i 13 (.literal (len + 27*2^32))
  return i

theorem callWith_eq (key : FlatSpec.Bytes) (counter len : Nat) :
    callWith key counter len (4+len/8) = Algebra.call key counter len := rfl

theorem call_model (key : FlatSpec.Bytes) (xs : List Assignment) (i counter len j : Nat)
    (hl : 4 ≤ j) (hu : j ≤ 12) :
    (callWith key counter len j).run ⟨i,xs⟩ =
    (i,⟨i+1,⟨i,13,.literal (len+27*2^32)⟩ :: ⟨i,12,.literal counter⟩ ::
      suffixRules i j (if i != 2 then keyRules i key xs else xs)⟩) := by
  have hp {α : Type} (x : α) : (pure x : Id α) = x := rfl
  simp only [callWith,StateT.run,Bind.bind,StateT.bind,MonadState.get,getThe,MonadStateOf.get,StateT.get,
    modify,modifyGet,MonadStateOf.modifyGet,StateT.modifyGet,hp,Algebra.fix,
    _root_.Std.Legacy.Range.forIn_eq_forIn_range',_root_.Std.Legacy.Range.size]
  split <;> interval_cases j <;> rfl

theorem suffix_eq (i : Row) (j : Nat) (hl : 4 ≤ j) (hu : j ≤ 12) (xs : Tape) :
    (batch (zeros i j hu) 0 xs).map assignment = suffixRules i.val j (xs.map assignment) := by
  interval_cases j <;> rfl

theorem scalar_embed (x : U64) : scalar (embed x) = x.val := by simp [scalar,embed]

def matchesKey (k : Key) (bs : FlatSpec.Bytes) :=
  ∀ j : Fin 4, (RustEval.get k j).val = low 8 (bs.drop (8*j.val))

theorem keys_eq (i : Row) (k : Key) (bs : FlatSpec.Bytes) (hk : matchesKey k bs) (xs : Tape) :
    (batch (keys i k) 0 xs).map assignment = keyRules i.val bs (xs.map assignment) := by
  rw [batch_keys]
  unfold matchesKey at hk
  simp only [List.map_cons,keys,assignment,scalar_embed,hk]
  rfl

end
end RustCall
