module
public import KeyedLoop

@[expose] public section
namespace RustFullKeyed

open Aeneas Aeneas.Std Result
open HistoricalProtocol RustFullReader Blake3Chunk

def prefixFlags (first : Bool) : Nat := 16 + if first then 1 else 0

def rootFlags (first : Bool) : Nat := 26 + if first then 1 else 0

def indexedPrefix (cv : CV) (first : Bool) (bs : Bytes) (count : Nat) : CV :=
  (List.range count).foldl (fun a i =>
    (Hash.output a ((bs.drop (64*i)).take 64) 0 (prefixFlags (first && i == 0))).1) cv

def hashBlocks (cv : CV) (first : Bool) : List Bytes → CV × CV
  | [] => Hash.output cv [] 0 (rootFlags first)
  | [m] => Hash.output cv m 0 (rootFlags first)
  | m :: next :: rest =>
    hashBlocks (Hash.output cv m 0 (prefixFlags first)).1 false (next :: rest)

theorem prefix_cons (cv : CV) (first : Bool) (m tail : Bytes) (width : m.length = 64)
    (count : Nat) :
    indexedPrefix cv first (m ++ tail) (count+1) =
      indexedPrefix (Hash.output cv m 0 (prefixFlags first)).1 false tail count := by
  unfold indexedPrefix
  rw [List.range_succ_eq_map]
  simp only [List.foldl_cons,Nat.mul_zero,List.drop_zero,Bool.and_true,beq_self_eq_true,List.foldl_map]
  have head : (m ++ tail).take 64 = m := by
    simpa only [width] using (List.take_left (l₁ := m) (l₂ := tail))
  rw [head]
  apply congrArg (fun f : CV → Nat → CV => (List.range count).foldl f
    (Hash.output cv m 0 (prefixFlags first)).1)
  funext cur i
  rw [show 64*(i+1) = m.length+64*i by omega,List.drop_append,
    List.drop_of_length_le (show m.length ≤ m.length+64*i by omega),List.nil_append,
    Nat.add_sub_cancel_left]
  have notFirst : (i+1 == (0 : Nat)) = false := by simp
  simp [notFirst]

theorem hashBlocks_indexed (cv : CV) (first : Bool) (bs : List Bytes)
    (width : ∀ b ∈ bs, b.length = 64) (nonempty : bs ≠ []) :
    hashBlocks cv first bs =
      let last := bs.length - 1
      Hash.output (indexedPrefix cv first bs.flatten last) (bs.flatten.drop (64*last))
        0 (rootFlags (first && last == 0)) := by
  induction bs generalizing cv first with
  | nil => exact (nonempty rfl).elim
  | cons m tail ih =>
    cases tail with
    | nil => simp [hashBlocks,indexedPrefix]
    | cons n rest =>
      have firstWidth := width m (by simp)
      have tailWidth : ∀ b ∈ n::rest, b.length = 64 := fun b h => width b (by simp [h])
      simp only [hashBlocks,List.flatten_cons,List.length_cons,Nat.add_sub_cancel]
      change hashBlocks _ _ (n::rest) = Hash.output
        (indexedPrefix cv first (m ++ (n::rest).flatten) (rest.length+1))
        ((m ++ (n::rest).flatten).drop (64*(rest.length+1))) 0
        (rootFlags (first && (rest.length+1 == 0)))
      rw [prefix_cons cv first m _ firstWidth,List.drop_append]
      have right : 64*(rest.length+1) - m.length = 64*rest.length := by omega
      rw [List.drop_of_length_le (show m.length ≤ 64*(rest.length+1) by omega),List.nil_append,right]
      rw [ih _ false tailWidth (by simp)]
      simp

private theorem sizes (bs : List Bytes) (width : ∀ b ∈ bs, b.length = 64) :
    bs.flatten.length = 64*bs.length := by
  induction bs with
  | nil => simp
  | cons x xs ih =>
    have h := width x (by simp)
    simp only [List.flatten_cons,List.length_append,List.length_cons,Nat.mul_succ,h]
    rw [ih (fun y hy => width y (by simp [hy]))]
    omega

theorem hashBlocks_chunk (cv : CV) (bs : List Bytes)
    (width : ∀ b ∈ bs, b.length = 64) (nonempty : bs ≠ []) :
    hashBlocks cv true bs = Hash.chunk cv bs.flatten 0 24 := by
  rw [hashBlocks_indexed cv true bs width nonempty]
  unfold Hash.chunk indexedPrefix
  dsimp only
  have len : (bs.flatten.length-1)/64 = bs.length-1 := by
    have positive : bs.length ≠ 0 := by simpa using nonempty
    rw [sizes bs width]
    omega
  rw [len]
  simp only [Bool.true_and,beq_iff_eq,prefixFlags,rootFlags]


def keyBytes (key : Key) : Bytes := key.val.map (fun x => UInt8.ofNat x.val)

theorem keyBytes_len (key : Key) : (keyBytes key).length = 32 := by
  rw [keyBytes,List.length_map]
  exact key.property

private theorem sliceWord (bs : Bytes) (offset : Nat) (bound : offset+8 ≤ bs.length) :
    FlatSpec.littleEndian 8 (BitVec.ofNat 64 (RosterSpec.le ((bs.drop offset).take 8))).toNat =
      (bs.drop offset).take 8 := by
  let piece := (bs.drop offset).take 8
  have len : piece.length = 8 := by simp only [piece,List.length_take,List.length_drop]; omega
  have small : RosterSpec.le piece < 2^64 := by
    have h := RosterSpec.le_lt piece
    rw [len] at h
    exact h
  change FlatSpec.littleEndian 8 (BitVec.ofNat 64 (RosterSpec.le piece)).toNat = piece
  rw [BitVec.toNat_ofNat,Nat.mod_eq_of_lt small]
  apply (RosterSpec.le_injective (by simp [len])).mp
  exact FlatSpec.littleEndian_read small

theorem key_words_bytes (key : Key) : wordBytes (keyWords key).val = keyBytes key := by
  let bs := keyBytes key
  have len : bs.length = 32 := keyBytes_len key
  unfold wordBytes keyWords
  rw [Array.from_val]
  have all : (List.range 4).map (fun i => (⟨BitVec.ofNat 64 (RosterSpec.le
          (List.map (fun x => UInt8.ofNat x.val) (List.take 8 (List.drop (8*i) key.val))))⟩ : U64)) =
      [0,8,16,24].map (fun offset => ⟨BitVec.ofNat 64 (RosterSpec.le ((bs.drop offset).take 8))⟩) := by
    rw [show List.range 4 = [0,1,2,3] by decide]
    simp only [List.map_cons,List.map_nil,bs,keyBytes,List.map_take,List.map_drop]
  rw [all]
  simp only [List.map_cons,List.map_nil,List.flatMap_cons,List.flatMap_nil,List.append_nil]
  change FlatSpec.littleEndian 8 (BitVec.ofNat 64 (RosterSpec.le ((bs.drop 0).take 8))).toNat ++
    (FlatSpec.littleEndian 8 (BitVec.ofNat 64 (RosterSpec.le ((bs.drop 8).take 8))).toNat ++
    (FlatSpec.littleEndian 8 (BitVec.ofNat 64 (RosterSpec.le ((bs.drop 16).take 8))).toNat ++
    FlatSpec.littleEndian 8 (BitVec.ofNat 64 (RosterSpec.le ((bs.drop 24).take 8))).toNat)) = bs
  rw [sliceWord _ _ (by omega),sliceWord _ _ (by omega),sliceWord _ _ (by omega),
    sliceWord _ _ (by omega)]
  have last : (bs.drop 24).take 8 = bs.drop 24 := by
    apply List.take_of_length_le
    rw [List.length_drop,len]
  rw [last]
  rw [show bs.drop 24 = (bs.drop 16).drop 8 by rw [List.drop_drop]]
  simp only [List.take_append_drop,List.drop_zero]
  rw [show bs.drop 16 = (bs.drop 8).drop 8 by rw [List.drop_drop],
    List.take_append_drop,List.take_append_drop]

end RustFullKeyed
