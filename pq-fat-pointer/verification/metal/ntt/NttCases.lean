import NttTwiddle
import NttGrid
import NttSchedule

/-!
# Executable agreement with the Rust scalar reference

A thread-by-thread run of the modelled dispatches on small shapes: the host's shape
arithmetic (`Shape`), the 32-bit row start, the nibble-table product and the `NTT_BF`
lists. The eval table is built here from the shift-and-add product, independently of
Rust. `cases.rs` prints `reference::transform` on the same inputs; `check.sh` compares.
-/

open MetalNtt

/-- `a^(2^64 - 2)` by square and multiply, low bit first. -/
def inv (a : W) : W := Id.run do
  let mut result : W := 1
  let mut b := a
  let mut e : Nat := 2 ^ 64 - 2
  for _ in [0:64] do
    if e % 2 = 1 then result := mul result b
    b := mul b b
    e := e / 2
  return result

/-- `generate_evals_from_subspace` for the basis `1, x, ..., x^(l-1)`. -/
def evalTable (l : Nat) : Array W := Id.run do
  let mut evals : Array W := (Array.range l).map fun i => BitVec.ofNat 64 (2 ^ i)
  let mut prev := 0
  for i in [1:l] do
    for k in [1:l - i + 1] do
      let v := evals[prev + k]!
      let first := evals[prev]!
      evals := evals.push (mul v (v ^^^ first))
    prev := prev + (l - i + 1)
  let mut start := 0
  for i in [0:l] do
    let inverse := inv evals[start]!
    for k in [0:l - i] do
      evals := evals.set! (start + k) (mul evals[start + k]! inverse)
    start := start + (l - i)
  return evals

/-- `ntt_twiddle` with the shader's 32-bit row arithmetic. -/
def twiddle32 (evals : Array W) (l layer block : Nat) : W := Id.run do
  let i := rowOf32 (BitVec.ofNat 32 l) (BitVec.ofNat 32 layer)
  let start := (rowStart32 (BitVec.ofNat 32 l) i).toNat
  let mut t : W := 0
  for j in [0:layer] do
    if block.testBit j then t := t ^^^ evals[start + 1 + j]!
  return t

/-- `NTT_BF` through the tables. -/
def bfT (x : Array W) (a b : Nat) (t : W) : Array W :=
  let xa := x[a]! ^^^ tableMul x[b]! t
  (x.set! a xa).set! b (x[b]! ^^^ xa)

def runGroup (layers : Nat) (x : Array W) (t : Nat → W) : Array W :=
  match layers with
  | 3 =>
    let x := bfT (bfT (bfT (bfT x 0 4 (t 0)) 1 5 (t 0)) 2 6 (t 0)) 3 7 (t 0)
    let x := bfT (bfT (bfT (bfT x 0 2 (t 1)) 1 3 (t 1)) 4 6 (t 2)) 5 7 (t 2)
    bfT (bfT (bfT (bfT x 0 1 (t 3)) 2 3 (t 4)) 4 5 (t 5)) 6 7 (t 6)
  | 2 => bfT (bfT (bfT (bfT x 0 2 (t 0)) 1 3 (t 0)) 0 1 (t 1)) 2 3 (t 2)
  | _ => bfT x 0 1 (t 0)

/-- One dispatch: every thread of every threadgroup, in grid order. -/
def dispatch (evals : Array W) (p : Shape) (data : Array W) : Array W := Id.run do
  let mut out := data
  for tg in [0:p.grid] do
    for tid in [0:p.tgThreads] do
      if p.item tg tid < p.items then
        let x := (Array.range p.radix).map fun q => data[p.word tg tid q]!
        let t := fun q => twiddle32 evals p.logD (p.layer + depth q) ((p.block tg <<< depth q) + sub q)
        let y := runGroup p.layers x t
        for q in [0:p.radix] do
          out := out.set! (p.word tg tid q) y[q]!
  return out

/-- The blit and the host's pass loop. -/
def encode (logD n start : Nat) (data : Array W) : Array W := Id.run do
  let evals := evalTable logD
  let blk := n * 2 ^ (logD - start)
  let mut buf := data
  for b in [1:2 ^ start] do
    for i in [0:blk] do
      buf := buf.set! (b * blk + i) buf[i]!
  let mut layer := start
  for _ in [0:logD] do
    if layer < logD then
      let layers := min (logD - layer) 3
      buf := dispatch evals { logD := logD, layer := layer, layers := layers, n := n } buf
      layer := layer + layers
  return buf

def input (i : Nat) : W :=
  let v : W := BitVec.ofNat 64 (i + 1) * 0x9E3779B97F4A7C15#64
  v ^^^ (v >>> 29)

def hex (w : W) : String :=
  let digits := Nat.toDigits 16 w.toNat
  String.ofList (List.replicate (16 - digits.length) '0' ++ digits)

def shapes : List (Nat × Nat × Nat) :=
  [(3, 2, 1), (4, 1, 1), (5, 3, 1), (6, 2, 1), (6, 3, 2), (7, 5, 1), (9, 2, 1), (10, 1, 3)]

def main : IO Unit := do
  for (logD, n, start) in shapes do
    let total := n * 2 ^ logD
    let msg := n * 2 ^ (logD - start)
    let data := (Array.range total).map fun i => if i < msg then input i else 0
    let out := encode logD n start data
    IO.println s!"{logD} {n} {start} {" ".intercalate (out.toList.map hex)}"
