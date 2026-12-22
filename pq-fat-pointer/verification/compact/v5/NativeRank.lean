module
public import MerkleFetch
public import MerkleSearch
public import NativeDistinct

/-! Binary lower-bound search as extracted from the native position reader.
    The returned gap is in bounds, including the empty and one-past cases. -/
@[expose] public section
namespace Compact.Portable.ReaderOrder
open Aeneas Aeneas.Std Result WP RustNonce ReaderNonce
open ReaderLeaves NativeDistinct

set_option maxHeartbeats 1200000

theorem rank_loop (src : Slice U64) (q : U64) (sorted : Ordered (keys src.val))
    (n : Nat) (lo hi : Usize) (band : Band (keys src.val) q.val lo.val hi.val)
    (span : hi.val - lo.val ≤ n) :
    transcript.Transcript.merkle_rank_loop src q lo hi ⦃ i =>
      Band (keys src.val) q.val i.val i.val ⦄ := by
  induction n generalizing lo hi with
  | zero =>
    have range := band.range
    have same : hi = lo := UScalar.eq_of_val_eq (by omega)
    subst hi
    have stop : ¬lo < lo := Nat.lt_irrefl _
    rw [transcript.Transcript.merkle_rank_loop,ite_eq_right stop,spec_ok]
    exact band
  | succ n ih =>
    rw [transcript.Transcript.merkle_rank_loop]
    by_cases next : lo < hi
    · have lt : lo.val < hi.val := next
      obtain ⟨delta,sub,hd,_⟩ := found (Usize.sub_spec lt.le)
      obtain ⟨half,div,hh⟩ := found (Usize.div_spec delta (by decide : (2#usize).val ≠ 0))
      have pair := ReaderSearch.middle _ _ lt
      rw [hd,show (2#usize).val = 2 by rfl] at hh
      obtain ⟨mid,add,hm⟩ := found (Usize.add_spec (by rw [hh]; scalar_tac :
        lo.val + half.val ≤ Usize.max))
      have inside : mid.val < hi.val := by omega
      have ok := Nat.lt_of_lt_of_le inside band.size
      have bound : mid.val < src.val.length := by simpa [keys] using ok
      obtain ⟨x,read,entry⟩ := found (Slice.index_usize_spec src mid bound)
      have key : (keys src.val)[mid.val] = x.val := by simp [keys,entry]
      simp only [next,ite_true,sub,bind_ok,div,add,read]
      by_cases small : x < q
      · have room : mid.val + (1#usize).val ≤ Usize.max :=
          Nat.le_trans bound src.property
        obtain ⟨a,inc,ha⟩ := found (Usize.add_spec room)
        rw [ite_eq_left small,inc,bind_ok]
        rw [show (1#usize).val = 1 by rfl] at ha
        apply ih a hi _ (by omega)
        rw [ha]
        exact band.raise sorted mid.val inside (by rw [key]; exact small)
      · rw [ite_eq_right small]
        apply ih lo mid _ (by omega)
        exact band.lowerTo sorted mid.val (by omega) inside
          (by rw [key]; exact Nat.le_of_not_lt small)
    · rw [ite_eq_right next,spec_ok]
      have same : hi = lo := UScalar.eq_of_val_eq (Nat.le_antisymm
        (Nat.le_of_not_lt next) band.range)
      subst hi
      exact band

theorem rank (src : Slice U64) (q : U64) (sorted : Ordered (keys src.val)) :
    transcript.Transcript.merkle_rank src q ⦃ i =>
      Band (keys src.val) q.val i.val i.val ⦄ := by
  unfold transcript.Transcript.merkle_rank
  apply rank_loop src q sorted src.len.val _ _ _ (Nat.sub_le ..)
  rw [show src.len.val = (keys src.val).length by simp [keys]]
  exact Band.start _ _

end Compact.Portable.ReaderOrder
