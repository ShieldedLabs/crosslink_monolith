import Quorum.Seat
import Circuit.Compile

/-! The quorum certificate circuit over a roster of four seats.

Public input, 13 words after the unit word: the roster commitment `rc` (4 words), the identity
digest `T` (4), the bitmap (1) and the certificate commitment `C` (4). The circuit states that
some roster of four (key, stake) seats and some signatures exist with:

  (a) the stake of the seats in the bitmap is a quorum: 3 * counted > 2 * total;
  (b) every seat in the bitmap has stake and a BLINCS signature, valid under its roster key, over
      BLAKE3 keyed by `T` of that key; the seats outside the bitmap count for nothing;
  (c) `C = derive_key(commitment, derive_key(header, T || bitmap) || R)`, with `R` the Merkle root
      of the four seat leaves: the BLAKE3 hash of a counted seat's signature bytes, zero otherwise;

and that the roster hashes to `rc`. -/

namespace Crosslink.Quorum
open Ironwood.R1CS.Circuit
open Ironwood.R1CS.Circuit.BodyBuilder

def seats : Nat := 4

def certificateName : String := "QuorumCertificate"

private def sum4 (xs : Array Bus) (width : Nat) : BuildM Bus := do
  let a ← add (Bus.extend xs[0]! width) (Bus.extend xs[1]! width)
  let b ← add (Bus.extend xs[2]! width) (Bus.extend xs[3]! width)
  add a b

/-- Statements (a) to (c) over the four public values. -/
def quorum (rc identity bitmap commitment : Bus) : BuildM Unit := do
  assertEq (Bus.slice bitmap seats (64 - seats)) (Bus.const 0 (64 - seats))

  let mut rosterLeaves : Array ArgBus := #[]
  let mut seatLeaves : Array ArgBus := #[]
  let mut stakes : Array Bus := #[]
  let mut counted : Array Bus := #[]
  for j in [:seats] do
    let o ← call seatName (ArgBus.ofBus (identity ++ #[bitmap[j]!])) 640
    rosterLeaves := rosterLeaves.push (ArgBus.ofBus (Bus.slice o 0 256))
    seatLeaves := seatLeaves.push (ArgBus.ofBus (Bus.slice o 256 256))
    stakes := stakes.push (Bus.slice o 512 64)
    counted := counted.push (Bus.slice o 576 64)

  let node (context : String) (l r : ArgBus) := deriveArgs context (l ++ r) 64
  let r01 ← callArg compress (node rosterNodeContext rosterLeaves[0]! rosterLeaves[1]!) 256
  let r23 ← callArg compress (node rosterNodeContext rosterLeaves[2]! rosterLeaves[3]!) 256
  callInto compress (node rosterNodeContext r01 r23) rc

  let s01 ← callArg compress (node seatNodeContext seatLeaves[0]! seatLeaves[1]!) 256
  let s23 ← callArg compress (node seatNodeContext seatLeaves[2]! seatLeaves[3]!) 256
  let seatRoot ← callArg compress (node seatNodeContext s01 s23) 256
  let header ← callArg compress (deriveArgs headerContext (ArgBus.ofBus (identity ++ bitmap)) 40) 256
  callInto compress (node commitmentContext header seatRoot) commitment

  -- Four 64-bit stakes sum below 2^66, so 68 bits hold three times the sum.
  let width := 68
  let total ← sum4 stakes width
  let signedStake ← sum4 counted width
  let tripled ← add signedStake (#[Form.zero] ++ Bus.slice signedStake 0 (width - 1))
  -- 3 * counted >= 2 * total + 1.
  discard <| subNoBorrow tripled (#[Form.one] ++ Bus.slice total 0 (width - 1))

def certificateChip : ChipDef := build certificateName 0 do
  let pub ← inputs (256 + 256 + 64 + 256)
  quorum (Bus.slice pub 0 256) (Bus.slice pub 256 256) (Bus.slice pub 512 64) (Bus.slice pub 576 256)
  return #[]

def defs : Array ChipDef :=
  #[certificateChip, seatChip, unrankChip, chainChip, nodeChip, Blake3.blake3CompressChip]

def compiled : CircuitLayout := Compile.kernel defs (batchPorts := true)

end Crosslink.Quorum
