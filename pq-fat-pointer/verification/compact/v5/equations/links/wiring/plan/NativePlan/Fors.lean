module
public import NativePlan.Fixed
@[expose] public section
namespace NativePlan
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup RustCall FlatProtocol PlanCost
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 500000

def path (prev index base : Nat) : Flow Nat := fun b => do
  let u ← PathStep.walk (PathStep.back b) (idx prev) (word index) (word base) 11#u32 0 11
  ok (u.1.val,PathStep.pass u.2)

theorem path_ok {k : Key} {key : FlatSpec.Bytes} {n : Nat}
    (hk : matchesKey k key) (hn : n+11 ≤ 561)
    (prev index base : Nat) (hp : prev < 561) (hi : index < 2048)
    (hb : base < 2^64) (ha : 2^15 ∣ base) :
    Align (path prev index base) (Algebra.path key prev index base 11 11)
      k k n (n+11) (fun i => i < 561) := by
  intro r e xs b bk bn record
  have iv := word_eq index (by omega)
  have bv := word_eq base hb
  have pv := idx_eq prev (by omega)
  obtain ⟨i,t,cs,ht,tn,tk,ta,tr,tp⟩ := PathStep.path_correct (PathStep.back b)
    (idx prev) (word index) (word base) 11#u32 11#u32 key (by change matchesKey b.key key;rw [bk];exact hk)
    (by rw [bv];exact ha) (by decide) (by decide) (by rw [iv];exact hi)
    (by change b.next.val+11 ≤ 561;omega) (by omega) record
  simp only [PathStep.back,pv,iv,bv,show (11#u32:U32).val = 11 by rfl] at tp tn tk
  have hl := ChainStep.path_bound key prev index base 11 11 (planned b.next xs)
    (by change b.next.val+11 ≤ 561;omega) hp
  rw [tp] at hl
  refine ⟨i.val,PathStep.pass t,cs,?_,hl,?_,tk.trans bk,ta,tr,tp⟩
  · simp only [path,StateT.run,show (11#u32:U32).val = 11 by rfl] at *
    rw [ht,bind_ok]
  · change t.next.val = n+11;omega

theorem leaf_address (ht t i : Nat) (hh : ht < 2^30) (htree : t < 16) (hi : i < 2048) :
    (5 <<< 54 ||| ht <<< 15 ||| t <<< 11 ||| i) = 5*2^54 + ht*2^15 + t*2^11+i ∧
    5*2^54 + ht*2^15 + t*2^11+i < 2^64 := by
  have h1 : 2^54 ∣ 5*2^54 := dvd_mul_left _ _
  have h2 : 2^15 ∣ 5*2^54 + ht*2^15 :=
    Nat.dvd_add (dvd_trans (by decide : 2^15 ∣ 2^54) h1) (dvd_mul_left _ _)
  have h3 : 2^11 ∣ 5*2^54 + ht*2^15 + t*2^11 :=
    Nat.dvd_add (dvd_trans (by decide : 2^11 ∣ 2^15) h2) (dvd_mul_left _ _)
  simp only [Nat.shiftLeft_eq]
  rw [PathStep.high_low _ _ _ h1 (by omega),PathStep.high_low _ _ _ h2 (by omega),
    PathStep.high_low _ _ _ h3 hi]
  exact ⟨rfl,by omega⟩

def root (packed ht t : Nat) (roots : Nodes) : Flow (ForInStep Nodes) := do
  let ix := packed >>> (11*t) % 2048
  let at' ← call (5 <<< 54 ||| ht <<< 15 ||| t <<< 11 ||| ix) 16
  let r ← path at' ix (6 <<< 54 ||| ht <<< 19 ||| t <<< 15)
  return .yield (some r :: roots)
end
end NativePlan
