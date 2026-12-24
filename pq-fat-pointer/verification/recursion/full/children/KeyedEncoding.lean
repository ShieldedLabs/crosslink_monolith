module
public import KeyedSchedule

@[expose] public section
namespace RustFullKeyed
open Blake3Chunk

/-- The independent 32-byte reader and writer agree on all key bytes. -/
theorem write_load_key (bs : Bytes) (len : bs.length = 32) :
    write (load 8 bs) = bs := by
  apply List.ext_getElem
  · simp [write,len]
  · intro i hi hj
    have small : i < 32 := by omega
    let start := 4*(i/4)
    let b := fun j => (bs.getD (start+j) 0).toNat
    let x := b 0+256*b 1+65536*b 2+16777216*b 3
    have byte (j : Nat) : b j < 256 := UInt8.toNat_lt _
    have fits : x < 2^32 := by
      have h0 := byte 0; have h1 := byte 1; have h2 := byte 2; have h3 := byte 3
      dsimp only [x]
      omega
    have place : start + i%4 = i := by dsimp only [start]; omega
    simp only [write,List.getElem_ofFn,load,Vector.getElem_ofFn,BitVec.toNat_ofNat]
    change UInt8.ofNat ((x % 2^32) / 256^(i%4)) = bs[i]
    rw [Nat.mod_eq_of_lt fits]
    have picked : (bs[i] : UInt8).toNat = b (i%4) := by
      simp only [b,place,List.getD, List.getElem?_eq_getElem hj,Option.getD_some]
    apply UInt8.toNat_inj.mp
    rw [UInt8.toNat_ofNat',picked]
    have digit := Nat.mod_lt i (by decide : 0 < 4)
    have cases : i%4=0 ∨ i%4=1 ∨ i%4=2 ∨ i%4=3 := by omega
    rcases cases with h|h|h|h <;> simp only [h] <;> dsimp only [x] <;>
      have h0 := byte 0 <;> have h1 := byte 1 <;> have h2 := byte 2 <;> have h3 := byte 3 <;>
      omega

/-- Fixed-size load treats omitted bytes as zero. Appending zero padding
    yields the exact same parsed chaining value. -/
theorem padded_key (bs : Bytes) (n : Nat) :
    load 8 (bs ++ List.replicate n 0) = load 8 bs := by
  have get (k : Nat) : (bs ++ List.replicate n 0).getD k 0 = bs.getD k 0 := by
    by_cases inside : k < bs.length
    · have more : k < (bs ++ List.replicate n 0).length := by
        simp only [List.length_append,List.length_replicate]; omega
      simp only [List.getD,List.getElem?_eq_getElem more,List.getElem?_eq_getElem inside,Option.getD_some,
        List.getElem_append_left inside]
    · have ends : bs.length ≤ k := by omega
      simp only [List.getD,List.getElem?_append_right ends,List.getElem?_eq_none ends,
        List.getElem?_replicate,Option.getD_none]
      split <;> rfl
  apply Vector.ext
  · intro i left
    simp only [load,Vector.getElem_ofFn,get]

end RustFullKeyed
