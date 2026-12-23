module
public import NativePlan.Base
@[expose] public section
namespace NativePlan
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup RustCall FlatProtocol PlanCost
noncomputable section
set_option maxRecDepth 2048

def call (addr len : Nat) : Flow Nat := fun b => do
  let u ← RustCall.root RustCall.evaluation b (word addr) (idx len)
  ok (u.1.val,u.2)

theorem call_ok {k : Key} {key : FlatSpec.Bytes} {n : Nat}
    (hk : matchesKey k key) (hn : n < 561)
    (addr len : Nat) (ha : addr < 2^64) (hl : len ≤ 64) :
    Align (call addr len) (Algebra.call key addr len) k k n (n+1) (fun i => i=n) := by
  intro r e xs b bk bn record
  have ll := idx_eq len (by omega)
  obtain ⟨t,cs,ht,tn,tk,ta,tr,tp⟩ :=
    call_correct b (word addr) (idx len) key (bk.symm ▸ hk) (by omega) (by omega) record
  refine ⟨b.next.val,t,cs,?_,bn,by omega,tk.trans bk,ta,tr,?_⟩
  · simp only [call,StateT.run,ht,bind_ok]
  · rw [word_eq addr ha,ll] at tp
    exact tp

def fixWord (i j v : Nat) : Flow Unit := fun b => do
  let t ← apply_fix b.sink (idx i) (idx j) (word v)
  ok ((),{b with sink := t})

theorem fixWord_ok {k : Key} {n : Nat} (i j v : Nat) (hi : i < 561) (hj : j < 18)
    (hv : v < 2^64) :
    Align (fixWord i j v) (Algebra.assign i j (.literal v)) k k n n (fun _ => True) := by
  intro r e xs b bk bn record
  have iv := idx_eq i (by omega)
  have jv := idx_eq j (by omega)
  let cmd := Command.fix (idx i) (idx j) (word v) (by omega) (by omega)
  obtain ⟨t,ht,tr⟩ := invoke_ok record cmd
  refine ⟨(),{b with sink := t},[cmd],?_,trivial,bn,bk,?_,tr,?_⟩
  · change Std.bind (invoke b.sink cmd) _ = _
    rw [ht,bind_ok]
  · rw [run,ht,bind_ok,run]
  · change ((),(⟨b.next.val,⟨i,j,.literal v⟩ :: xs.map assignment⟩ : Algebra.Plan)) = _
    simp only [planned,List.foldl_cons,List.foldl_nil,cmd,emit,List.map_cons,
      assignment,iv,jv,RustCall.scalar_embed,word_eq _ hv]

def copy4 (i j prev : Nat) : Flow Unit := fun b => do
  let t ← apply_copy b.sink (idx i) (idx j) (idx prev) 4#usize
  ok ((),{b with sink := t})

theorem copy4_ok {k : Key} {n : Nat} (i j prev : Nat) (hi : i < 561) (hj : j ≤ 14)
    (hp : prev < 561) :
    Align (copy4 i j prev) (Algebra.copy i j 4 prev) k k n n (fun _ => True) := by
  intro r e xs b bk bn record
  have iv := idx_eq i (by omega)
  have jv := idx_eq j (by omega)
  have pv := idx_eq prev (by omega)
  have h : (idx j).val + (4#usize:Idx).val ≤ 18 := by change _+4 ≤ 18;omega
  let cmd := Command.copy (idx i) (idx j) (idx prev) 4#usize (by omega) (by omega) (by decide) h
  obtain ⟨t,ht,tr⟩ := invoke_ok record cmd
  refine ⟨(),{b with sink := t},[cmd],?_,trivial,bn,bk,?_,tr,?_⟩
  · change Std.bind (invoke b.sink cmd) _ = _
    rw [ht,bind_ok]
  · rw [run,ht,bind_ok,run]
  · conv => lhs;rw [←iv,←jv,←pv]
    simp only [Algebra.copy,_root_.Std.Legacy.Range.forIn_eq_forIn_range',_root_.Std.Legacy.Range.size]
    rfl

def withKey {A : Type} (k : Key) (f : Flow A) : Flow A :=
  fun b => f.run {b with key := k}

theorem switch {A : Type} {k l key : Key} {n last : Nat} {p : A → Prop}
    {m : Flow A} {m' : Model A} (h : Align m m' l key n last p) :
    Align (withKey l m) m' k key n last p := by
  intro r e xs b bk bn record
  exact h {b with key := l} rfl bn record
end
end NativePlan
