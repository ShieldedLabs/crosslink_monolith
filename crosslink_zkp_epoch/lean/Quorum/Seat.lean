import Circuit.Blake3
import Quorum.Unrank

/-! One roster seat: its roster leaf, a full BLINCS-128 verification of its signature, and the
hash of the signature bytes. Every hash is one invocation of Epoch's BLAKE3 compression chip, or
of one of the two chips below that fuse a compression with the choice it feeds.

The verification follows `blincs_ref.py` (`verify`) call for call: 3 compressions for the message
digest, 16 x 12 + 5 for FORS, and for each of the three hypertree layers 64 x 4 chain steps,
21 for the fold and one for each level of its Merkle path. That is 1,061 compressions: a chain
always spends its four steps, and a thermometer bit decides whether a step hashes or passes its
input on. -/

namespace Crosslink.Quorum
open Ironwood.R1CS.Circuit
open Ironwood.R1CS.Circuit.BodyBuilder

def compress : String := Blake3.compressName

/-- KEYED_HASH, CHUNK_START, CHUNK_END and ROOT: a single-block keyed BLAKE3 output. -/
def xofFlags : Nat := 0x1B

/-- DERIVE_KEY_MATERIAL, CHUNK_START, CHUNK_END and ROOT. -/
def deriveFlags : Nat := 0x4B

def sigBytes : Nat := 6656

/-- A BLINCS counter tweak: the domain in bits 54 to 57 and each field at its shift. -/
def tweak (dom : Nat) (fields : Array (Bus × Nat)) : Bus := Id.run do
  let mut t := Bus.const (dom <<< 54) 64
  for (b, shift) in fields do
    for i in [:b.size] do
      t := t.set! (shift + i) b[i]!
  return t

/-- Arguments of one keyed single-block compression at counter `t` over `len` bytes of `data`. -/
def xofArgs (key data : ArgBus) (t : Bus) (len : Nat) : ArgBus :=
  key ++ ArgBus.padZero data 512 ++ ArgBus.ofBus t ++ ArgBus.const len 32 ++ ArgBus.const xofFlags 32

/-- Arguments of `blake3::derive_key(context, data)` for at most 64 bytes of `data`. -/
def deriveArgs (context : String) (data : ArgBus) (len : Nat) : ArgBus :=
  Blake3.compressArgs (Blake3.deriveKeyContext context) data 0 len deriveFlags

def low (a : ArgBus) : ArgBus := a.extract 0 128

def chainName : String := "qChain"

/-- One WOTS chain step: P, x, counter, active. Returns H(x) when active, else x. -/
def chainChip : ChipDef := build chainName 8 do
  let x ← inputs (256 + 128 + 64 + 1)
  let v := Bus.slice x 256 128
  let h ← Blake3.compressBody (Bus.slice x 0 256 ++ Bus.extend v 512 ++ Bus.slice x 384 64 ++
    Bus.const 16 32 ++ Bus.const xofFlags 32) false
  let (out, _) ← swap x[448]! v (Bus.slice h 0 128)
  return out

def nodeName : String := "qNode"

/-- One Merkle step: P, current, sibling, counter, side. The sibling goes first when side is set. -/
def nodeChip : ChipDef := build nodeName 8 do
  let x ← inputs (256 + 128 + 128 + 64 + 1)
  let (l, r) ← swap x[576]! (Bus.slice x 256 128) (Bus.slice x 384 128)
  let h ← Blake3.compressBody (Bus.slice x 0 256 ++ Bus.extend (l ++ r) 512 ++ Bus.slice x 512 64 ++
    Bus.const 32 32 ++ Bus.const xofFlags 32) false
  return Bus.slice h 0 128

def nodeArgs (p cur : ArgBus) (sib t : Bus) (side : Form) : ArgBus :=
  p ++ cur ++ ArgBus.ofBus sib ++ ArgBus.ofBus t ++ #[Arg.bound side]

def rosterLeafContext : String := "crosslink_zkp_epoch 2026-12-18 roster leaf v1"
def rosterNodeContext : String := "crosslink_zkp_epoch 2026-12-18 roster node v1"
def seatNodeContext : String := "crosslink_zkp_epoch 2026-12-18 seat node v1"
def headerContext : String := "crosslink_zkp_epoch 2026-12-18 header v1"
def commitmentContext : String := "crosslink_zkp_epoch 2026-12-18 commitment v1"

def seatName : String := "qSeat"

/-- Offset in the 30-bit hypertree index and height of each layer's tree. -/
def layers : Array (Nat × Nat) := #[(0, 8), (8, 8), (16, 14)]

/-- Input: T (256 bits) and whether the seat is counted. Private: the seat's key (P, root), its
stake, 6,656 signature bytes and the digit hints of the three layers. Output: roster leaf, seat
leaf (the signature's BLAKE3 hash, or zero when not counted), stake, and the stake counted. -/
def seatChip : ChipDef := build seatName 0 do
  let inp ← inputs 257
  let msgKey := Bus.slice inp 0 256
  let signed := inp[256]!
  let seed ← priv 256
  let root ← priv 128
  let stake ← priv 64
  let sig ← priv (8 * sigBytes)
  let hints ← priv (3 * 4 * chains)
  let p := ArgBus.ofBus seed
  let bytes (off len : Nat) : ArgBus := ArgBus.ofBus (Bus.slice sig (8 * off) (8 * len))

  let rosterLeaf ← call compress
    (deriveArgs rosterLeafContext (ArgBus.ofBus (seed ++ root ++ stake)) 56) 256

  -- The signed message is BLAKE3 keyed by T over the 48-byte key.
  let msg ← callArg compress (xofArgs (ArgBus.ofBus msgKey) (ArgBus.ofBus (seed ++ root))
    (Bus.const 0 64) 48) 256
  let kMsg ← callArg compress (xofArgs p (bytes 0 32) (tweak 1 #[]) 32) 256
  let dMsg ← callArg compress (xofArgs kMsg msg (Bus.const 0 64) 32) 256
  let digest ← call compress (xofArgs p dMsg (tweak 2 #[]) 32) 256
  let ht := Bus.slice digest 176 30

  let mut forsRoots : ArgBus := #[]
  for ti in [:16] do
    let sel := Bus.slice digest (11 * ti) 11
    let base := 32 + 192 * ti
    let tree := Bus.const ti 4
    let mut cur := low (← callArg compress
      (xofArgs p (bytes base 16) (tweak 5 #[(ht, 15), (tree, 11), (sel, 0)]) 16) 256)
    for h in [1:12] do
      let t := tweak 6 #[(ht, 19), (tree, 15), (Bus.const h 4, 11), (Bus.slice sel h (11 - h), 0)]
      cur ← callArg nodeName
        (nodeArgs p cur (Bus.slice sig (8 * (base + 16 * h)) 128) t sel[h - 1]!) 128
    forsRoots := forsRoots ++ cur
  let mut folded : ArgBus := #[]
  for i in [:4] do
    let t := tweak 7 #[(ht, 4), (Bus.const i 2, 0)]
    folded := folded ++ low (← callArg compress
      (xofArgs p (forsRoots.extract (512 * i) (512 * i + 512)) t 64) 256)
  let mut signedDigest ← call compress (xofArgs p folded (tweak 7 #[(ht, 4), (Bus.const 1 1, 2)]) 64) 128

  let mut pos := 32 + 3072
  for ell in [:layers.size] do
    let (off, height) := layers[ell]!
    let leaf := Bus.slice ht off height
    let tree := Bus.slice ht (off + height) (30 - off - height)
    let layer := Bus.const ell 2
    let g := Bus.slice hints (4 * chains * ell) (4 * chains)
    callInto unrankName (ArgBus.ofBus g) signedDigest
    let mut level : ArgBus := #[]
    for ci in [:chains] do
      let mut x := bytes (pos + 16 * ci) 16
      for s in [:4] do
        let t := tweak 9 #[(layer, 44), (tree, 22), (leaf, 8), (Bus.const ci 6, 2), (Bus.const s 2, 0)]
        x ← callArg chainName
          (p ++ x ++ ArgBus.ofBus t ++ #[Arg.bound (digitAtLeast g ci (4 - s))]) 128
      level := level ++ x
    pos := pos + 16 * chains
    for lv in [:3] do
      let mut next : ArgBus := #[]
      for i in [:16 >>> (2 * lv)] do
        let t := tweak 10 #[(layer, 42), (tree, 20), (leaf, 6), (Bus.const lv 2, 4), (Bus.const i 4, 0)]
        next := next ++ low (← callArg compress
          (xofArgs p (level.extract (512 * i) (512 * i + 512)) t 64) 256)
      level := next
    for h in [1:height + 1] do
      let t := tweak 11 #[(layer, 40), (tree, 18), (Bus.const h 4, 14), (Bus.slice leaf h (height - h), 0)]
      let args := nodeArgs p level (Bus.slice sig (8 * (pos + 16 * (h - 1))) 128) t leaf[h - 1]!
      if h == height then
        signedDigest ← call nodeName args 128
      else
        level ← callArg nodeName args 128
    pos := pos + 16 * height
  assert! pos == sigBytes
  eqIf signed signedDigest root

  -- BLAKE3 of the signature bytes: six chunks of 1,024 bytes, one of 512, then the parent tree.
  let mut cvs : Array ArgBus := #[]
  for ch in [:7] do
    let blocks := if ch == 6 then 8 else 16
    let mut cv := Blake3.ivArg
    for b in [:blocks] do
      let flags := (if b == 0 then Blake3.chunkStart else 0) + (if b + 1 == blocks then Blake3.chunkEnd else 0)
      cv ← callArg compress (Blake3.compressArgs cv (bytes (1024 * ch + 64 * b) 64) ch 64 flags) 256
    cvs := cvs.push cv
  let parent (l r : ArgBus) (flags : Nat) := Blake3.compressArgs Blake3.ivArg (l ++ r) 0 64 flags
  let p01 ← callArg compress (parent cvs[0]! cvs[1]! Blake3.parentFlag) 256
  let p23 ← callArg compress (parent cvs[2]! cvs[3]! Blake3.parentFlag) 256
  let p45 ← callArg compress (parent cvs[4]! cvs[5]! Blake3.parentFlag) 256
  let left ← callArg compress (parent p01 p23 Blake3.parentFlag) 256
  let right ← callArg compress (parent p45 cvs[6]! Blake3.parentFlag) 256
  let sigHash ← call compress (parent left right (Blake3.parentFlag + Blake3.rootFlag)) 256

  let mut seatLeaf : Bus := #[]
  for i in [:256] do
    seatLeaf := seatLeaf.push (← product signed sigHash[i]!)
  let mut counted : Bus := #[]
  for i in [:64] do
    counted := counted.push (← product signed stake[i]!)
  -- A counted seat has stake.
  eqIf signed #[← anyBit stake] #[Form.one]
  return rosterLeaf ++ seatLeaf ++ stake ++ counted

end Crosslink.Quorum
