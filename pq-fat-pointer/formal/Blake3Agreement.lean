module

public import Blake3Chunk
public import ApplicationHash
import Mathlib.Tactic.IntervalCases

/-!
# From the BLAKE3 gates to a separate one-chunk specification

The circuit program emits two half-steps per G and indexes blocks by
position. The direct specification computes each G as a unit and recurs
on the remaining bytes. This file connects both dataflows for every
input in the application's domain. No signature or hash security property
is assumed or inferred from this agreement.
-/

@[expose] public section
namespace Blake3Agreement
open FatPointer.Blake3

def put (v : State) (a b c d : Fin 16) (x y z w : Word) : State :=
  (((v.set a x).set b y).set c z).set d w

theorem overwrite (v : State) (a b c d : Fin 16) (x y z w x' y' z' w' : Word) :
    put (put v a b c d x y z w) a b c d x' y' z' w' = put v a b c d x' y' z' w' := by
  apply Vector.ext
  intro i _
  by_cases ha : a.val = i <;> by_cases hb : b.val = i <;>
    by_cases hc : c.val = i <;> by_cases hd : d.val = i <;>
    simp only [put, Vector.getElem_set, ha, hb, hc, hd, ite_true, ite_false]

theorem second (v : State) (a b c d : Fin 16) (x y z w m : Word)
    (ba : b ≠ a) (ca : c ≠ a) (da : d ≠ a) (cb : c ≠ b) (db : d ≠ b) (dc : d ≠ c) :
    step (put v a b c d x y z w) ⟨a,b,c,d,m,8,7⟩ =
      let x' := x + y + m
      let w' := (w ^^^ x').rotateRight 8
      let z' := z + w'
      let y' := (y ^^^ z').rotateRight 7
      put v a b c d x' y' z' w' := by
  have ra : (put v a b c d x y z w).get a = x := by
    simp only [put, Vector.get_eq_getElem, Vector.getElem_set, Fin.val_inj, ba, ca, da,
      ite_false, ite_true]
  have rb : (put v a b c d x y z w).get b = y := by
    simp only [put, Vector.get_eq_getElem, Vector.getElem_set, Fin.val_inj, cb, db, ite_false,
      ite_true]
  have rc : (put v a b c d x y z w).get c = z := by
    simp only [put, Vector.get_eq_getElem, Vector.getElem_set, Fin.val_inj, dc, ite_false,
      ite_true]
  have rd : (put v a b c d x y z w).get d = w := by
    simp only [put, Vector.get_eq_getElem, Vector.getElem_set_self]
  simp only [step, update, mixD, ra, rb, rc, rd]
  apply overwrite

/-- The two carry-producing half-steps use exactly the words and
rotations of one G. Its four state indices must be distinct. -/
theorem pair (v : State) (a b c d : Fin 16) (x y : Word)
    (ba : b ≠ a) (ca : c ≠ a) (da : d ≠ a) (cb : c ≠ b) (db : d ≠ b) (dc : d ≠ c) :
    (g a b c d x y).foldl step v = Blake3Chunk.g v a b c d x y := by
  let ax := v.get a + v.get b + x
  let dx := (v.get d ^^^ ax).rotateRight 16
  let cx := v.get c + dx
  let bx := (v.get b ^^^ cx).rotateRight 12
  exact second v a b c d ax bx cx dx y ba ca da cb db dc

theorem round (v m : State) : (roundPlan m).foldl step v = Blake3Chunk.round v m := by
  simp (disch := decide) only [roundPlan, List.foldl_append, pair]
  rfl

theorem permute (m : State) : permutation.map m.get = Blake3Chunk.permute m := by
  apply Vector.ext
  intro i hi
  rw [Vector.getElem_map]
  interval_cases i <;> rfl

theorem rounds (n : Nat) (v m : State) :
    (FatPointer.Blake3.rounds n m).foldl step v = Blake3Chunk.rounds n v m := by
  induction n generalizing v m with
  | zero => rfl
  | succ n ih =>
    rw [FatPointer.Blake3.rounds, Blake3Chunk.rounds, List.foldl_append, round, permute, ih]

theorem init (b : Block) :
    initial b =
      Blake3Chunk.initial b.key b.control[0] b.control[1] b.control[2] b.control[3] := by
  apply Vector.ext
  intro i hi
  unfold initial
  rw [Vector.getElem_append]
  split
  · rw [Vector.getElem_append]
    interval_cases i <;> rfl
  · interval_cases i <;> rfl

/-- The modeled seven-round word compressor implements exactly the first
eight output words of the direct specification. -/
theorem compression (b : Block) :
    compress b =
      Blake3Chunk.compress b.key b.message b.control[0] b.control[1] b.control[2] b.control[3] := by
  rw [compress, rounds, init]
  rfl

/-- Exact gate correctness for every choice of input words, 336 proposed
carry words and eight output words. No assumptions on the contents. -/
theorem gates (b : Block) (cs : List Word) (out : Digest) :
    (cs.length = 336 ∧ ∀ w ∈ wires b cs out, w.holds) ↔
      cs = carries b ∧ out =
        Blake3Chunk.compress b.key b.message b.control[0] b.control[1] b.control[2] b.control[3] := by
  rw [wires_iff, compression]

theorem load (n : Nat) (input : List UInt8) :
    ApplicationHash.words n input = Blake3Chunk.load n input := by
  apply Vector.ext
  intro i _
  simp only [ApplicationHash.words, Blake3Chunk.load, Vector.getElem_ofFn]
  congr 1
  omega

theorem write (cv : Digest) : ApplicationHash.digestBytes cv = Blake3Chunk.write cv := by
  simp only [ApplicationHash.digestBytes, Blake3Chunk.write, List.ofFn_eq_map,
    Nat.shiftRight_eq_div_pow, Nat.pow_mul]

theorem packed (cv : Digest) (m : State) (lo hi len flags : Word) :
    compress ⟨cv, m, #v[lo, hi, len, flags]⟩ = Blake3Chunk.compress cv m lo hi len flags := by
  exact compression ⟨cv, m, #v[lo, hi, len, flags]⟩

theorem block (cv : Digest) (input : List UInt8) (counter : Nat) (flags : Word) :
    ApplicationHash.compressBlock cv input counter flags = Blake3Chunk.block cv input counter flags := by
  simp only [ApplicationHash.compressBlock, packed, load, Nat.shiftRight_eq_div_pow,
    show (2 : Nat)^32 = 4294967296 by decide, Blake3Chunk.block]

/-- Reindex the fold after the first block. This auxiliary definition
agrees with the application fold for a whole input. -/
def indexed (cv : Digest) (mode : Word) (first : Bool) (bs : List UInt8) (counter : Nat) : Digest :=
  let last := (bs.length - 1) / 64
  let flags := fun i => if i = 0 ∧ first = true then mode ||| 1 else mode
  let value := (List.range last).foldl (fun v i =>
    Blake3Chunk.block v ((bs.drop (64 * i)).take 64) 0 (flags i)) cv
  Blake3Chunk.block value (bs.drop (64 * last)) counter (flags last ||| 2 ||| 8)

theorem shift (cv : Digest) (mode : Word) (first : Bool) (bs : List UInt8) (counter : Nat)
    (more : 64 < bs.length) :
    indexed cv mode first bs counter =
      indexed (Blake3Chunk.block cv (bs.take 64) 0 (if first then mode ||| 1 else mode))
        mode false (bs.drop 64) counter := by
  have size : (bs.length - 1) / 64 = ((bs.drop 64).length - 1) / 64 + 1 := by
    rw [List.length_drop]
    omega
  have pos (i : Nat) : 64 * (i + 1) = 64 + 64 * i := by omega
  unfold indexed
  simp only [size, List.range_succ_eq_map, List.foldl_cons, List.foldl_map, Nat.mul_zero,
    List.drop_zero, List.drop_drop, pos, Nat.succ_ne_zero, true_and, false_and, and_false,
    Bool.false_eq_true, ite_false]

theorem indexed_stream (cv : Digest) (mode : Word) (first : Bool) (bs : List UInt8)
    (counter : Nat) :
    indexed cv mode first bs counter = Blake3Chunk.stream cv mode first bs counter := by
  rw [Blake3Chunk.stream]
  split
  · have size : (bs.length - 1) / 64 = 0 := by omega
    simp only [indexed, size, List.range_zero, List.foldl_nil, Nat.mul_zero, List.drop_zero,
      true_and]
  · rw [shift _ _ _ _ _ (by omega), indexed_stream]
termination_by bs.length
decreasing_by rw [List.length_drop]; omega

/-- Indexed processing and streaming agree, including an empty last
block for empty input and a full last block at a positive multiple of 64. -/
theorem chunk (cv : Digest) (mode : Word) (bs : List UInt8) (counter : Nat) :
    ApplicationHash.chunk cv mode bs counter = Blake3Chunk.stream cv mode true bs counter := by
  rw [← indexed_stream]
  simp only [ApplicationHash.chunk, indexed, and_true, block]

/-- The last requested byte is in the range of a permitted output length. -/
theorem window (counter : Nat) : counter < 2^58 ↔ 64 * counter + 32 < 2^64 := by
  omega

/-- Exact keyed-hash domain and byte output, including XOF offsets.
The two algorithms use different word loaders and different block order
descriptions. Omitting a counter selects the first 32 bytes. -/
theorem keyed (key input : List UInt8) (counter : Nat) :
    Blake3Chunk.keyed key input counter =
      if key.length = 32 ∧ input.length ≤ 1024 ∧ counter < 2^58 then
        some (ApplicationHash.xof key input counter)
      else none := by
  simp only [Blake3Chunk.keyed, ApplicationHash.xof, load, write, chunk]

theorem keyed_zero (key input : List UInt8) (hk : key.length = 32) (hi : input.length ≤ 1024) :
    Blake3Chunk.keyed key input = some (ApplicationHash.keyed key input) := by
  rw [keyed, ite_eq_left ⟨hk, hi, by decide⟩, ApplicationHash.xof_zero]

/-- Both domain derivation and material processing use the same
single-chunk convention. Context and material lengths are independent. -/
theorem derive (context material : List UInt8) :
    Blake3Chunk.derive context material =
      if context.length ≤ 1024 ∧ material.length ≤ 1024 then
        some (ApplicationHash.derive context material)
      else none := by
  simp only [Blake3Chunk.derive, ApplicationHash.derive, write, chunk]
  rfl

end Blake3Agreement
