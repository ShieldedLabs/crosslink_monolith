import Circuit.Builder

/-! The BLINCS WOTS-MT digit encoding, checked in the direction a circuit can afford.

BLINCS maps a 16-byte digest to 64 digits in 0..4 with fixed bucket sizes (23, 14, 12, 9, 6) by
unranking four bit slices (57, 35, 24, 12 bits) in the combinatorial number system
(`blincs_ref.py`, `wots_mt_unrank`). Unranking is injective, so the circuit takes the digits as a
private hint and ranks them: one pass over the 64 chains for each of the digits 0 to 3, with a
one-hot state (p, m) = (positions still unassigned seen so far, positions given this digit so far).
A chain that takes the digit adds C(p, m + 1), a constant chosen by the one-hot state. -/

namespace Crosslink.Quorum
open Ironwood.R1CS.Circuit
open Ironwood.R1CS.Circuit.BodyBuilder

def choose (n k : Nat) : Nat := Id.run do
  if k > n then return 0
  let k := if k > n - k then n - k else k
  let mut r := 1
  for i in [1:k + 1] do
    r := r * (n - k + i) / i
  return r

def chains : Nat := 64

/-- For each of the digits 0 to 3: positions still unassigned, positions that take the digit, and
the width of its slice of the digest. -/
def buckets : Array (Nat × Nat × Nat) := #[(64, 23, 57), (41, 14, 35), (27, 12, 24), (15, 9, 12)]

def unrankName : String := "qUnrank"

/-- Whether the digit of chain `c` is at least `k`, read from four thermometer bits a chain. -/
def digitAtLeast (g : Bus) (c k : Nat) : Form :=
  if k == 0 then Form.one else if k >= 5 then Form.zero else g[4 * c + (k - 1)]!

private def bump (st : Array (Array Form)) (p m : Nat) (f : Form) : Array (Array Form) :=
  st.set! p (st[p]!.set! m (Form.xor st[p]![m]! f))

/-- Input: 256 thermometer bits. Output: the 128-bit digest those digits encode. -/
def unrankChip : ChipDef := build unrankName 0 do
  let g ← inputs (4 * chains)
  for c in [:chains] do
    for k in [1:4] do
      emitGate (digitAtLeast g c (k + 1)) (Form.inv (digitAtLeast g c k)) Form.zero
  let mut out : Bus := #[]
  for d in [:buckets.size] do
    let (n, k, nb) := buckets[d]!
    assert! 2 ^ nb <= choose n k && choose n k < 2 ^ (nb + 1)
    let width := nb + 1
    let mut st : Array (Array Form) := Array.replicate (n + 1) (Array.replicate (k + 1) Form.zero)
    st := bump st 0 0 Form.one
    let mut acc : Bus := Bus.const 0 width
    for c in [:chains] do
      let skip := digitAtLeast g c (d + 1)
      let pick := Form.xor (digitAtLeast g c d) skip
      -- A state survives a step only if the remaining chains can still complete the bucket.
      let live (p m : Nat) : Bool :=
        p <= n && m <= k && k - m <= n - p && c + 1 - p <= chains - n && n - p <= chains - (c + 1)
      let mut next := st
      let mut term : Bus := Bus.const 0 width
      for p in [:n + 1] do
        for m in [:k + 1] do
          let s := st[p]![m]!
          if s.isEmpty then continue
          let a ← product pick s
          let b ← product skip s
          next := bump next p m (Form.xor a b)
          if live (p + 1) (m + 1) then
            next := bump next (p + 1) (m + 1) a
            let v := choose p (m + 1)
            term := Array.ofFn fun (i : Fin width) =>
              if (v >>> i.val) &&& 1 == 1 then Form.xor term[i.val]! a else term[i.val]!
          if live (p + 1) m then
            next := bump next (p + 1) m b
      -- A state the step left behind keeps no weight: the chain moved on or fell off.
      for p in [:n + 1] do
        for m in [:k + 1] do
          if !(live p m) then
            next := next.set! p (next[p]!.set! m Form.zero)
      st := next
      if term.any (fun f => !f.isEmpty) then
        acc ← add acc term
    assertEq #[st[n]![k]!] #[Form.one]
    assertEq #[acc[nb]!] #[Form.zero]
    out := out ++ Bus.slice acc 0 nb
  return out

end Crosslink.Quorum
