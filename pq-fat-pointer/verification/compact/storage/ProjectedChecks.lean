import Projected
open FatPointer.HashRounds.Projected

private def ones (reader : Round → Column64 → ℕ → ℕ → Bool)
    (w : ℕ) (p : Array U) (slot : ℕ) : List ℕ :=
  (List.range w).filter fun i => checked reader w p slot i == some true

private def check (read : Round → Column64 → ℕ → ℕ → Bool) : Bool :=
  let p : Array U := #[0x0004000000000001, 0x0000000800020000]
  let b : Array U := #[0x8000000000000000, 1, 1, 0x8000000000000000]
  ((List.range 4).map (ones read 16 p) == [[0],[2],[1],[3]]) &&
  (ones read 32 p 0 == [0,18]) && (ones read 32 p 1 == [3,17]) &&
  (ones read 64 p 0 == [0,17,35,50]) &&
  (ones read 128 b 0 == [0,63,64,127]) &&
  (ones read 128 #[1,2,1,2] 0 == []) &&
  (checked read 8 p 0 0 == none) && (checked read 128 p 0 0 == none) &&
  (checked read 64 b 0 0 == none) && (checked read 16 p 4 0 == none) &&
  (checked read 16 p 0 16 == none) && (checked read 128 b 0 128 == none)

#guard check scalar
#guard check packed
#eval ("independent scalar, packed", check scalar, check packed)

-- One input bit, one arbitrary supplied carry bit and one affine bit.
private def wire (a : FatPointer.HashRounds.FieldWires.Bits) (iv : Bool) :=
  (a 0 ^^ a 1152) ^^ iv

private def sample : Cache := fun bit k =>
  if bit.val = 0 then
    (#[0x0004000000000001, 0x0000000800020000, 0x4000000000008000, 0] : Array U)[k]?.getD 0
  else if bit.val = 1152 then
    (#[1, 0x80, 0x800, 0x8000] : Array U)[k]?.getD 0
  else 0

private def registersAgree : Bool :=
  [Round.r4, .r5, .r6, .r7].all fun r =>
    (List.range (span r / 2)).all fun k =>
      postWire r sample wire k == register r (wireColumn sample wire) k

private def widthsAgree : Bool :=
  let x : Limbs := fun i => (#[1,0x8000000000000000,7] : Array U)[i.val]?.getD 0
  let y : Limbs := fun i => (#[3,0x2000000000000000,5] : Array U)[i.val]?.getD 0
  let step := fun a => [x,y,x].foldl accumulate (bucket a x)
  step false == [2,0xa000000000000000,2] && step true == [2,0xa000000000000000,2,2]

#guard registersAgree
#guard widthsAgree
#eval ("post-wire registers, 3/4-word buckets", registersAgree, widthsAgree)
