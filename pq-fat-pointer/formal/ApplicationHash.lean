module

public import Compression

/-!
Single-chunk BLAKE3 for the flat application relation, following §2 of the
[BLAKE3 specification](https://github.com/BLAKE3-team/BLAKE3-specs/blob/ac784c9f22a48327782f042ec2f4d8126b3b1744/blake3.tex#L200-L468).
All functions are total. The caller checks the input lengths documented below.
No multi-chunk trees or arbitrary-length output buffers are modeled here.
-/

@[expose] public section
namespace ApplicationHash
open FatPointer.Blake3

def iv : Digest := #v[
  0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
  0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19]

/-- Parse little-endian words. An incomplete final block is zero-padded. -/
def words (n : Nat) (bs : List UInt8) : Vector Word n :=
  Vector.ofFn fun i =>
    let byte := fun j => (bs.getD (4 * i.val + j) 0).toNat
    BitVec.ofNat 32 (byte 0 + 256 * (byte 1 + 256 * (byte 2 + 256 * byte 3)))

/-- Serialize the first eight output words in little-endian order. -/
def digestBytes (cv : Digest) : List UInt8 :=
  (List.finRange 32).map fun i =>
    UInt8.ofNat (cv[i.val / 4].toNat >>> (8 * (i.val % 4)))

def compressBlock (cv : Digest) (bs : List UInt8) (counter : Nat)
    (flags : Word) : Digest :=
  compress { key := cv
             message := words 16 bs
             control := #v[BitVec.ofNat 32 counter, BitVec.ofNat 32 (counter >>> 32),
                           BitVec.ofNat 32 bs.length, flags] }

/-- Each input has a last block, including the empty input. Full non-final
    blocks use chunk index zero. Only the final compression uses the requested
    output counter. The mode applies to every block. -/
def chunk (key : Digest) (mode : Word) (bs : List UInt8) (counter : Nat) : Digest :=
  let last := (bs.length - 1) / 64
  let flags := fun i => if i = 0 then mode ||| 1 else mode  -- CHUNK_START
  let cv := (List.range last).foldl (fun cv i =>
    compressBlock cv ((bs.drop (64 * i)).take 64) 0 (flags i)) key
  compressBlock cv (bs.drop (64 * last)) counter (flags last ||| 2 ||| 8)  -- CHUNK_END, ROOT

/-- BLAKE3 derive_key. Context and material each contain at most 1024 bytes.
    Context bytes are the encoding of the agreed domain string. -/
def derive (context material : List UInt8) : List UInt8 :=
  let contextKey := chunk iv 32 context 0  -- DERIVE_KEY_CONTEXT
  digestBytes (chunk contextKey 64 material 0)  -- DERIVE_KEY_MATERIAL

/-- BLAKE3 keyed_hash for a 32-byte key and at most 1024 message bytes. -/
def keyed (key message : List UInt8) : List UInt8 :=
  digestBytes (chunk (words 8 key) 16 message 0)  -- KEYED_HASH

/-- The 32 bytes of keyed BLAKE3 output starting at byte `64 * counter`.
    The application supplies a 32-byte key and a block of at most 64 bytes.
    The requested window fits the specified output range for `counter < 2^58`. -/
def xof (key block : List UInt8) (counter : Nat) : List UInt8 :=
  digestBytes (chunk (words 8 key) 16 block counter)

theorem digestBytes_length (cv : Digest) : (digestBytes cv).length = 32 := by
  simp only [digestBytes, List.length_map, List.length_finRange]

private theorem digestByte (cv : Digest) (i j : Nat) (hi : i < 8) (hj : j < 4) :
    ((digestBytes cv).getD (4 * i + j) 0).toNat = (cv[i].toNat / 2 ^ (8 * j)) % 2 ^ 8 := by
  have idx : 4 * i + j < (digestBytes cv).length := by rw [digestBytes_length]; omega
  rw [List.getD_eq_getElem?_getD, List.getElem?_eq_getElem idx]
  simp only [Option.getD_some, digestBytes, List.getElem_map, List.getElem_finRange,
    Fin.val_cast, Nat.mul_add_div (by decide : 0 < 4), Nat.div_eq_of_lt hj, Nat.add_zero,
    Nat.mul_add_mod, Nat.mod_eq_of_lt hj, UInt8.toNat_ofNat', Nat.shiftRight_eq_div_pow]

/-- A serialized digest can be passed on as the next 32-byte key without
    changing its words or their order. -/
theorem words_digestBytes (cv : Digest) : words 8 (digestBytes cv) = cv := by
  apply Vector.ext
  intro i hi
  simp only [words, Vector.getElem_ofFn, digestByte cv i 0 hi (by decide),
    digestByte cv i 1 hi (by decide), digestByte cv i 2 hi (by decide),
    digestByte cv i 3 hi (by decide)]
  apply BitVec.eq_of_toNat_eq
  rw [BitVec.toNat_ofNat]
  have := cv[i].isLt
  omega

@[simp] theorem derive_length (context material : List UInt8) :
    (derive context material).length = 32 := digestBytes_length _

@[simp] theorem keyed_length (key message : List UInt8) :
    (keyed key message).length = 32 := digestBytes_length _

@[simp] theorem xof_length (key block : List UInt8) (counter : Nat) :
    (xof key block counter).length = 32 := digestBytes_length _

theorem xof_zero (key block : List UInt8) : xof key block 0 = keyed key block := rfl

/-- A nonempty chunk ends with 1–64 bytes, even at an exact multiple of 64.
    Every earlier block is complete. -/
theorem block_bounds (bs : List UInt8) (cap : bs.length ≤ 1024) :
    let last := (bs.length - 1) / 64
    last < 16 ∧
    (∀ i < last, ((bs.drop (64 * i)).take 64).length = 64) ∧
    (bs.drop (64 * last)).length ≤ 64 ∧
    (0 < bs.length → 0 < (bs.drop (64 * last)).length) := by
  simp only [List.length_take, List.length_drop]
  refine ⟨by omega, ?_, by omega, by omega⟩
  intro i hi
  omega

/-- On a single message block this XOF window is one invocation of the
    word-level compressor with KEYED_HASH, ROOT, CHUNK_END and CHUNK_START. -/
theorem xof_eq_compress (key block : List UInt8) (counter : Nat) (h : block.length ≤ 64) :
    xof key block counter =
      digestBytes (compress {
        key := words 8 key
        message := words 16 block
        control := #v[BitVec.ofNat 32 counter, BitVec.ofNat 32 (counter >>> 32),
                      BitVec.ofNat 32 block.length, 27] }) := by
  have hz : (block.length - 1) / 64 = 0 := by omega
  simp only [xof, chunk, hz, List.range_zero, List.foldl_nil, Nat.mul_zero, List.drop_zero]
  rfl

end ApplicationHash
