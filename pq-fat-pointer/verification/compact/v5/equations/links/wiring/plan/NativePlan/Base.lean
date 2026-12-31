module
public import ChainStep.Layer
@[expose] public section
namespace NativePlan
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup RustCall FlatProtocol PlanCost
noncomputable section
set_option maxRecDepth 2048
abbrev Machine := RustCall.Builder Evaluation
abbrev Flow := StateT Machine Result
abbrev Model := Algebra.Build

def Align {A : Type} (m : Flow A) (m' : Model A) (k key : Key) (n last : Nat)
    (post : A → Prop) : Prop :=
  ∀ {r e : Row → E} {xs : Tape} (b : Machine), b.key = k → b.next.val = n →
    Recorded r e xs b.sink →
    ∃ v t cs,
      m.run b = ok (v,t) ∧ post v ∧ t.next.val = last ∧ t.key = key ∧
      run b.sink cs = ok t.sink ∧ Recorded r e (cs.foldl emit xs) t.sink ∧
      m'.run (planned b.next xs) = (v,planned t.next (cs.foldl emit xs))

variable {A B : Type} {m : Flow A} {m' : Model A} {k l key : Key}
  {n u last : Nat} {p : A → Prop} {q : B → Prop}

theorem unit (a : A) (ha : p a) : Align (pure a) (pure a) k k n n p := by
  intro r e xs b bk bn record
  exact ⟨a,b,[],rfl,ha,bn,bk,rfl,record,rfl⟩

theorem seq {f : A → Flow B} {g : A → Model B}
    (first : Align m m' k l n u p)
    (second : ∀ a, p a → Align (f a) (g a) l key u last q) :
    Align (m >>= f) (m' >>= g) k key n last q := by
  intro r e xs b bk bn record
  obtain ⟨v,t,cs,ht,hv,tn,tk,ta,tr,tp⟩ := first b bk bn record
  obtain ⟨w,s,ds,hs,hw,sn,sk,sa,sr,sp⟩ := second v hv t tk tn tr
  refine ⟨w,s,cs++ds,?_,hw,sn,sk,?_,?_,?_⟩
  · rw [StateT.run_bind,ht]
    exact (bind_ok ..).trans hs
  · rw [PathStep.run_append,ta,bind_ok];exact sa
  · rw [List.foldl_append]; exact sr
  · rw [PlanCost.bind,tp,List.foldl_append];exact sp

theorem seq_yield {post : A → Prop}
    {as' : List B} {fm : B → A → Flow (ForInStep A)}
    {gm : B → A → Model (ForInStep A)}
    (a : A) (x : B)
    (first : Align (fm x a) (gm x a) k l n u
      (fun z => ∃ v, z = .yield v ∧ p v))
    (second : ∀ a, p a → Align (forIn as' a fm) (forIn as' a gm) l key u last
      post) :
    Align (forIn (x::as') a fm) (forIn (x::as') a gm) k key n last post := by
  rw [List.forIn_cons,List.forIn_cons]
  apply seq first
  rintro _ ⟨v,rfl,hv⟩
  exact second v hv

def idx (j : Nat) : Idx := ⟨BitVec.ofNat System.Platform.numBits j⟩
def word (v : Nat) : U64 := ⟨BitVec.ofNat 64 v⟩
def byte (v : Nat) : U8 := ⟨BitVec.ofNat 8 v⟩
theorem idx_eq (j : Nat) (h : j ≤ 561) : (idx j).val = j := by
  change (BitVec.ofNat System.Platform.numBits j).toNat = j
  rw [BitVec.toNat_ofNat,Nat.mod_eq_of_lt]
  exact lt_of_le_of_lt h (by scalar_tac)
theorem word_eq (v : Nat) (h : v < 2^64) : (word v).val = v := by
  change (BitVec.ofNat 64 v).toNat = _
  rw [BitVec.toNat_ofNat,Nat.mod_eq_of_lt h]
theorem byte_eq (v : Nat) (h : v ≤ 4) : (byte v).val = v := by
  change (BitVec.ofNat 8 v).toNat = _
  rw [BitVec.toNat_ofNat,Nat.mod_eq_of_lt (by omega)]
theorem low_bound (bs : FlatSpec.Bytes) : low 8 bs < 2^64 := by
  exact lt_of_lt_of_le (RosterSpec.le_lt _) (show 256^(bs.take 8).length ≤ 256^8 from
    Nat.pow_le_pow_right (by decide) (by simp))
end
end NativePlan
