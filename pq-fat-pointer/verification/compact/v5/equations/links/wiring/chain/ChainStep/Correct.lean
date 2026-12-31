module
public import ChainStep.Outer
@[expose] public section
namespace ChainStep
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup RustCall FlatProtocol PlanCost
noncomputable section
set_option maxRecDepth 2048

theorem base_address (l rem leaf : Nat) (hl : l < 3) (hr : rem < 2^22) (hn : leaf < 2^14) :
    (9 <<< 54 ||| l <<< 44 ||| rem <<< 22 ||| leaf <<< 8) =
      9*2^54 + l*2^44 + rem*2^22 + leaf*256 ∧
    256 ∣ (9*2^54 + l*2^44 + rem*2^22 + leaf*256) ∧
    9*2^54 + l*2^44 + rem*2^22 + leaf*256 < 2^64 := by
  have h1 : 2^54 ∣ 9*2^54 := dvd_mul_left _ _
  have h2 : 2^44 ∣ 9*2^54 + l*2^44 :=
    Nat.dvd_add (by decide) (dvd_mul_left _ _)
  have h3 : 2^22 ∣ 9*2^54 + l*2^44 + rem*2^22 :=
    Nat.dvd_add (dvd_trans (by decide : 2^22 ∣ 2^44) h2) (dvd_mul_left _ _)
  simp only [Nat.shiftLeft_eq]
  rw [PathStep.high_low _ _ _ h1 (by omega),PathStep.high_low _ _ _ h2 (by omega),
    PathStep.high_low _ _ _ h3 (by omega)]
  exact ⟨rfl,Nat.dvd_add (dvd_trans (by decide : 256 ∣ 2^22) h3) (dvd_mul_left _ _),by omega⟩

theorem digit_bound (x : Nat) : ∀ d ∈ FatPointer.Wots.digits x,d ≤ 4 := by
  intro d h
  have hb := (FatPointer.Wots.digits_correct x).1.mem_iff.mp h
  simp [FatPointer.Wots.buckets] at hb
  omega

theorem digit_sum (x : Nat) : (FatPointer.Wots.digits x).sum = 89 := by
  rw [(FatPointer.Wots.digits_correct x).1.sum_eq]
  decide

theorem table (buf : Heads) :
    QuadStep.decode (Std.Array.to_slice buf) = decode buf := by
  rw [QuadStep.decode,Std.Array.val_to_slice];rfl

theorem chains_correct {r e : Row → E} {xs : Tape} (b : Builder Evaluation)
    (base : U64) (ds : Digits) (x : Nat) (key : FlatSpec.Bytes)
    (hk : matchesKey b.key key) (align : 256 ∣ base.val)
    (hd : digits ds = FatPointer.Wots.digits x) (hn : b.next.val+89 ≤ 561)
    (record : Recorded r e xs b.sink) :
    ∃ buf t cs out,
      root eval b ds base = ok (buf,t) ∧
      t.next.val = b.next.val + 89 ∧ t.key = b.key ∧
      run b.sink cs = ok t.sink ∧ Recorded r e (cs.foldl emit xs) t.sink ∧
      (forIn (FatPointer.Wots.digits x).zipIdx [] (chain key base.val)).run
        (planned b.next xs) = (out,planned t.next (cs.foldl emit xs)) ∧
      QuadStep.Valid (QuadStep.decode (Std.Array.to_slice buf)) ∧
      QuadStep.decode (Std.Array.to_slice buf) = out.reverse := by
  let empty : Heads := Std.Array.repeat 64#usize none
  have h : decode empty = [].reverse ++ List.replicate (FatPointer.Wots.digits x).length none := by
    simp [empty,decode,Std.Array.repeat_val,(FatPointer.Wots.digits_cost x).1]
  obtain ⟨buf,t,cs,out,ht,tn,tk,ta,tr,tp,yg,yo⟩ :=
    outer b base 0#usize empty ds key hk align _ hd (by
      rw [(FatPointer.Wots.digits_cost x).1];rfl) (digit_bound x)
      (by rw [digit_sum];exact hn) [] rfl (by simp [valid]) h record
  rw [digit_sum] at tn
  refine ⟨buf,t,cs,out,ht,tn,tk,ta,tr,tp,?_,(table buf).trans yo⟩
  rw [table,yo]
  exact valid_quad (by simpa [valid] using yg)
end
end ChainStep
