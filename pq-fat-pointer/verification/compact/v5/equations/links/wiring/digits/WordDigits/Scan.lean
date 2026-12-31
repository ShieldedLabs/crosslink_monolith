module
public import WordDigits.Slot
@[expose] public section
namespace WordDigits
open Aeneas Aeneas.Std Result ScalarBridge RustEval FatPointer.Wots
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 1300000

theorem scan (d : U8) (xs : List Nat) (a : Slots) (n k j : Idx) (r : U64)
    (rest tail : List Nat)
    (hd : d.val < 4) (hn : n.val ≤ 64) (hk : k.val < 24) (hj : j.val = xs.length)
    (hl : rest.length+k.val = n.val) (hr : r.val < n.val.choose k.val)
    (hv : ∀ y ∈ rest, d.val < y)
    (hu : live d.val xs = unrank d.val n.val k.val r.val rest)
    (ha : data a = (xs.map (mask d.val)).reverse ++ tail) :
    ∃ z, place_loop a n d k r j = ok z ∧
      data z = (xs.map (mask (d.val+1))).reverse ++ tail := by
  induction xs generalizing a n k j r rest tail with
  | nil =>
    have e := (unrank_correct d.val n.val k.val r.val rest hl hv hr).1.length_eq
    rw [←hu,List.length_append,List.length_replicate] at e
    change 0 = _ at e
    have stop : ¬ k > 0#usize := by change ¬k.val > 0;omega
    exact ⟨a,by rw [place_loop,ite_eq_right stop],ha⟩
  | cons x xs ih =>
    rw [place_loop]
    by_cases go : k > 0#usize
    · have pos : 0 < k.val := go
      rw [List.length_cons] at hj
      have more : j > 0#usize := by change j.val > 0;omega
      obtain ⟨j',stepj,jv⟩ := pred j more
      have je : j'.val = xs.length := by omega
      rw [view] at ha
      rw [view]
      obtain ⟨v,hv',vv,hw⟩ := slot a j' _ _ _ (by rw [List.length_reverse,List.length_map];exact je) ha
      rw [ite_eq_left go,ite_eq_left more,stepj,bind_ok,hv',bind_ok]
      by_cases before : x < d.val
      · have neq : v ≠ 4#u8 := by
          rw [mask,ite_eq_left before] at vv
          intro h; rw [h] at vv; change 4 = x at vv;omega
        have same : mask d.val x = mask (d.val+1) x := by
          simp only [mask,ite_eq_left before,ite_eq_left (by omega : x < d.val+1)]
        have he : live d.val (x::xs) = live d.val xs := by simp [live, Nat.not_le.mpr before]
        rw [same] at ha
        rw [he] at hu
        rw [ite_eq_right neq]
        exact ih _ _ _ _ _ _ _ hn hk je hl hr hv hu ha
      · have cur : v = 4#u8 := UScalar.eq_of_val_eq (by rw [vv,mask,ite_eq_right before];rfl)
        have he : live d.val (x::xs) = x :: live d.val xs := by simp [live,Nat.le_of_not_lt before]
        rw [he] at hu
        obtain ⟨n',stepn,nv⟩ := pred n (by omega)
        obtain ⟨k',stepk,kv⟩ := pred k pos
        obtain ⟨t,b,term,ht,hb,hterm,tv⟩ := use_table n' k (by omega) hk
        rw [ite_eq_left cur,stepn,bind_ok,ht,bind_ok,hb,bind_ok,hterm,bind_ok]
        rw [nv,kv,Nat.choose_succ_succ'] at hr
        rw [nv,kv,unrank] at hu
        rw [←kv] at hu hr
        by_cases take : term ≤ r
        · have test : n'.val.choose k.val ≤ r.val := by rw [←tv];exact take
          rw [ite_eq_left test,List.cons.injEq] at hu
          obtain ⟨r',stepr,rv,_⟩ := RustYmm.of_spec (UScalar.sub_spec
            (show term.val ≤ r.val from take))
          obtain ⟨a',store,ad⟩ := hw d
          rw [ite_eq_left take,stepr,bind_ok,store,bind_ok,stepk,bind_ok]
          have eq : mask (d.val+1) x = d.val := by rw [hu.1];simp [mask]
          rw [eq]
          rw [tv] at rv
          exact ih _ n' k' j' r' rest _ (by omega) (by omega) je (by omega) (by omega) hv
            (by rw [rv];exact hu.2) ad
        · have test : ¬ n'.val.choose k.val ≤ r.val := by rw [←tv];exact take
          rw [ite_eq_right test] at hu
          have hbnd : k.val ≤ n'.val := by
            by_contra! bad
            rw [Nat.choose_eq_zero_of_lt bad] at test
            omega
          cases rest with
          | nil => simp only [List.length_nil] at hl;omega
          | cons y ys =>
            rw [List.length_cons] at hl
            have hy := hv y (by simp)
            have hy' : ∀ z ∈ ys, d.val < z := fun z hz => hv z (by simp [hz])
            simp only [List.headD_cons,List.tail_cons,List.cons.injEq] at hu
            have same : mask d.val x = mask (d.val+1) x := by
              have e := hu.1
              simp [mask,before,show ¬x < d.val+1 by omega]
            rw [same] at ha
            rw [ite_eq_right take]
            exact ih _ n' k j' r ys _ (by omega) hk je (by omega) (by omega) hy' hu.2 ha
    · have e : k.val = 0 := by change ¬k.val > 0 at go;omega
      have eq : live d.val (x::xs) = rest := by
        rw [hu,e];cases n.val <;> rfl
      rw [ite_eq_right go,stable_mask _ _ (by rw [eq];exact hv)]
      exact ⟨a,rfl,ha⟩
end
end WordDigits
