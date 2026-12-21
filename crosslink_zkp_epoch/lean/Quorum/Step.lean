import Quorum.Certificate

/-! One step of the certificate tree: the quorum certificate circuit, and the append of its leaf.

The tree is a binary Merkle tree of depth 32 over 32-byte leaves, every leaf zero until written.
Its state is the number of leaves written and the root. Public input, 23 words after the unit
word: `rc`, `T`, bitmap and `C` as in `Certificate.lean`, then the count before the step (1), the
root before it (4), the root after it (4) and a zero word. On top of statements (a) to (c) the
circuit states:

  (d) with `leaf = derive_key(tree leaf, C || rc)`, some 32 siblings lead from a zero leaf at
      index `count` to the root before, and from `leaf` at the same index to the root after.

The count after the step is `count + 1`; the verifier adds it. This circuit checks no earlier
proof: a chain of steps is as many proofs, each verified, each root handed to the next. -/

namespace Crosslink.Quorum
open Ironwood.R1CS.Circuit
open Ironwood.R1CS.Circuit.BodyBuilder

def treeLeafContext : String := "crosslink_zkp_epoch 2026-12-18 tree leaf v1"
def treeNodeContext : String := "crosslink_zkp_epoch 2026-12-18 tree node v1"
def treeDepth : Nat := 32

def pairName : String := "qPair"

/-- One step of a path over 32-byte nodes: key, current, sibling, side. Returns the keyed
derivation of the two nodes, the sibling first when side is set. -/
def pairChip : ChipDef := build pairName 8 do
  let x ← inputs (256 + 256 + 256 + 1)
  let (l, r) ← swap x[768]! (Bus.slice x 256 256) (Bus.slice x 512 256)
  Blake3.compressBody (Bus.slice x 0 256 ++ l ++ r ++ Bus.const 0 64 ++ Bus.const 64 32 ++
    Bus.const deriveFlags 32) false

def stepName : String := "QuorumStep"

def stepChip : ChipDef := build stepName 0 do
  let pub ← inputs (256 + 256 + 64 + 256 + 64 + 256 + 256 + 64)
  let rc := Bus.slice pub 0 256
  let commitment := Bus.slice pub 576 256
  let count := Bus.slice pub 832 64
  let before := Bus.slice pub 896 256
  let after := Bus.slice pub 1152 256
  let siblings ← priv (256 * treeDepth)
  assertEq (Bus.slice count treeDepth (64 - treeDepth)) (Bus.const 0 (64 - treeDepth))
  assertEq (Bus.slice pub 1408 64) (Bus.const 0 64)
  quorum rc (Bus.slice pub 256 256) (Bus.slice pub 512 64) commitment

  let key := Blake3.deriveKeyContext treeNodeContext
  let mut old : ArgBus := ArgBus.const 0 256
  let mut new ← callArg compress (deriveArgs treeLeafContext (ArgBus.ofBus (commitment ++ rc)) 64) 256
  for h in [:treeDepth] do
    let tail := ArgBus.ofBus (Bus.slice siblings (256 * h) 256) ++ #[Arg.bound count[h]!]
    if h + 1 == treeDepth then
      callInto pairName (key ++ old ++ tail) before
      callInto pairName (key ++ new ++ tail) after
    else
      old ← callArg pairName (key ++ old ++ tail) 256
      new ← callArg pairName (key ++ new ++ tail) 256
  return #[]

def stepDefs : Array ChipDef :=
  #[stepChip, seatChip, unrankChip, chainChip, nodeChip, pairChip, Blake3.blake3CompressChip]

def stepCompiled : CircuitLayout := Compile.kernel stepDefs (batchPorts := true)

end Crosslink.Quorum
