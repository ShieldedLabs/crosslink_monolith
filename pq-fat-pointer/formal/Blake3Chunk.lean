module

/-!
# BLAKE3 for one chunk

A direct reading of [BLAKE3 §2](https://github.com/BLAKE3-team/BLAKE3-specs/blob/ac784c9f22a48327782f042ec2f4d8126b3b1744/blake3.tex#L229-L468).
Use only Lean's prelude. No application, constraint or extracted Rust
code is imported. Each public operation returns the first 32 bytes of
one output block. The second half of a block and multi-chunk messages
are outside this application contract.
-/

@[expose] public section
namespace Blake3Chunk

abbrev Bytes := List UInt8
abbrev Word := BitVec 32
abbrev CV := Vector Word 8
abbrev Words := Vector Word 16

def iv : CV :=
  #v[0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
     0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19]

/-- Parse successive groups of four bytes, using zero past the end. -/
def load (n : Nat) (input : Bytes) : Vector Word n :=
  Vector.ofFn fun i =>
    let offset := 4 * i.val
    let b := fun j => (input.getD (offset + j) 0).toNat
    BitVec.ofNat 32 (b 0 + 256 * b 1 + 65536 * b 2 + 16777216 * b 3)

def write (cv : CV) : Bytes :=
  List.ofFn fun i : Fin 32 =>
    UInt8.ofNat (cv[i.val / 4].toNat / 256 ^ (i.val % 4))

/-- G reads four state words. Each addition wraps at 32 bits. -/
def g (state : Words) (a b c d : Fin 16) (x y : Word) : Words :=
  let a₁ := state[a] + state[b] + x
  let d₁ := (state[d] ^^^ a₁).rotateRight 16
  let c₁ := state[c] + d₁
  let b₁ := (state[b] ^^^ c₁).rotateRight 12
  let a₂ := a₁ + b₁ + y
  let d₂ := (d₁ ^^^ a₂).rotateRight 8
  let c₂ := c₁ + d₂
  let b₂ := (b₁ ^^^ c₂).rotateRight 7
  (((state.set a a₂).set b b₂).set c c₂).set d d₂

/-- Four columns, then four diagonals. -/
def round (v m : Words) : Words :=
  let v := g v 0 4 8 12 m[0] m[1]
  let v := g v 1 5 9 13 m[2] m[3]
  let v := g v 2 6 10 14 m[4] m[5]
  let v := g v 3 7 11 15 m[6] m[7]
  let v := g v 0 5 10 15 m[8] m[9]
  let v := g v 1 6 11 12 m[10] m[11]
  let v := g v 2 7 8 13 m[12] m[13]
  g v 3 4 9 14 m[14] m[15]

def permute (m : Words) : Words :=
  #v[m[2], m[6], m[3], m[10], m[7], m[0], m[4], m[13],
     m[1], m[11], m[12], m[5], m[9], m[14], m[15], m[8]]

def rounds : Nat → Words → Words → Words
  | 0, v, _ => v
  | n + 1, v, m => rounds n (round v m) (permute m)

def initial (cv : CV) (low high size flags : Word) : Words :=
  #v[cv[0], cv[1], cv[2], cv[3], cv[4], cv[5], cv[6], cv[7],
     iv[0], iv[1], iv[2], iv[3], low, high, size, flags]

/-- Truncated compression, with the two halves of the counter in order. -/
def compress (cv : CV) (block : Words) (low high size flags : Word) : CV :=
  let v := rounds 7 (initial cv low high size flags) block
  Vector.ofFn fun i => v[i.val] ^^^ v[i.val + 8]

def block (cv : CV) (input : Bytes) (counter : Nat) (flags : Word) : CV :=
  compress cv (load 16 input)
    (BitVec.ofNat 32 counter) (BitVec.ofNat 32 (counter / 4294967296))
    (BitVec.ofNat 32 input.length) flags

/-- Consume a full non-final block while more than 64 bytes remain.
    A final block of 0 through 64 bytes is always present. The index of
    the unique input chunk is zero. Its root uses the output counter. -/
def stream (cv : CV) (mode : Word) (first : Bool) (input : Bytes) (counter : Nat) : CV :=
  let start := if first then mode ||| 1 else mode
  if input.length ≤ 64 then
    block cv input counter (start ||| 2 ||| 8)
  else
    let next := block cv (input.take 64) 0 start
    stream next mode false (input.drop 64) counter
termination_by input.length
decreasing_by simp only [List.length_drop]; omega

/-- The 32 output bytes at offset `64 * counter` in keyed mode. -/
def keyed (key input : Bytes) (counter : Nat := 0) : Option Bytes :=
  if key.length = 32 ∧ input.length ≤ 1024 ∧ counter < 2^58 then
    some (write (stream (load 8 key) 16 true input counter))
  else none

/-- Context bytes are the agreed UTF-8 domain without a terminator. -/
def derive (context material : Bytes) : Option Bytes :=
  if context.length ≤ 1024 ∧ material.length ≤ 1024 then
    let key := stream iv 32 true context 0
    some (write (stream key 64 true material 0))
  else none

end Blake3Chunk
