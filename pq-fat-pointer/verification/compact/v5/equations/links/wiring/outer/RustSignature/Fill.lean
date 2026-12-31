module
public import RustSignature.Flow
public import DigestWindow.Native
@[expose] public section
namespace RustSignature
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup FlatProtocol FlatSpec
open Compact.Portable RustPilot
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 700000

variable {A : Type}

def fillRest (i : Idx) (j : Nat) (ws : List Nat) (n m : Nat) : NativePlan.Flow PUnit :=
  forIn (List.range' n m) PUnit.unit (DigestWindow.putOne i.val j ws)

theorem split (i : Idx) (j : Nat) (ws : List Nat) (n m : Nat) (b : State)
    (k : PUnit → State → Result A) :
    exec (fillRest i j ws n (m+1)) b k =
    (do let t ← eval.fix b.sink i (NativePlan.idx (j+n)) (NativePlan.word (ws[n]?.getD 0))
        exec (fillRest i j ws (n+1) m) {b with sink := t} k) := by
  simp only [fillRest,List.range'_succ,List.forIn_cons,DigestWindow.putOne,seq,
    fix_word,pure_exec,idx_val]

theorem empty (i : Idx) (j : Nat) (ws : List Nat) (n : Nat) (b : State)
    (k : PUnit → State → Result A) :
    exec (fillRest i j ws n 0) b k = k PUnit.unit b := by
  simp only [fillRest,List.range'_zero,List.forIn_nil,pure_exec]

theorem whole (i : Idx) (j : Nat) (ws : List Nat) (b : State)
    (k : Unit → State → Result A) :
    exec (DigestWindow.fill i.val j ws) b k =
      exec (fillRest i j ws 0 ws.length) b (fun _ t => k () t) := by
  simp only [DigestWindow.fill,fillRest]

theorem plus_idx (i j : Idx) (h : i.val+j.val ≤ 561) :
    i + j = ok (NativePlan.idx (i.val+j.val)) := by
  obtain ⟨v,hv,eq⟩ := RustYmm.of_spec (Usize.add_spec (x:=i) (y:=j) (by scalar_tac))
  rw [hv,←eq,idx_val]

theorem read {n : Idx} (a : Vec n U64) (j : Idx) (h : j.val < n.val) :
    Std.Array.index_usize a j = ok (NativePlan.word ((PathWords.limbs a)[j.val]?.getD 0)) := by
  have inb : j.val < a.val.length := by rw [a.property];exact h
  rw [RustEval.ix _ j h,PathWords.limbs,List.getElem?_map,List.getElem?_eq_getElem inb,
    Option.map_some,Option.getD_some,word_val]
  rfl

theorem length {n : Idx} {T : Type} (a : Vec n T) :
    Std.Slice.len (Std.Array.to_slice a) = n := by
  apply UScalar.eq_of_val_eq
  change (Std.Array.to_slice a).val.length = n.val
  rw [Std.Array.val_to_slice,a.property]

theorem loop0 (b : State) (p : Path) (msg j : Idx) (m : Nat) (h : j.val + m = 6) :
    Builder.signature_loop0 eval b p msg j =
      exec (fillRest msg 4 (PathWords.limbs p.pk) j.val m) b
        (fun _ s => ok (s,p.pk,p.digest,p.messages)) := by
  induction m generalizing b j with
  | zero =>
    have ge : ¬j < 6#usize := by change ¬j.val < 6;omega
    rw [Builder.signature_loop0,lift,bind_ok,length,ite_eq_right ge,empty]
  | succ m ih =>
    have lt : j < 6#usize := by change j.val < 6;omega
    have jv := NativePlan.idx_eq (j.val+1) (by omega)
    rw [Builder.signature_loop0,lift,bind_ok,length,ite_eq_left lt,
      plus_idx _ _ (by scalar_tac),bind_ok,read _ _ lt,bind_ok,split]
    congr 1;funext t
    rw [plus_idx _ _ (by scalar_tac),bind_ok]
    have eq : (NativePlan.idx (j.val+(1#usize:Idx).val)).val = j.val+1 := jv
    rw [ih _ _ (by omega),eq]
end
end RustSignature
