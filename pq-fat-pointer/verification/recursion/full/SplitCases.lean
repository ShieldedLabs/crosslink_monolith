import FullSplit

open Compact.SplitLanes

-- Four message rows, two replicas. Distinct bytes identify the source
-- lane and row without allocating the full experimental workspace.
private def msg (i : Nat) : UInt64 :=
  0x0706050403020100 + UInt64.ofNat (i + 1)

private def seed : Transform 4 8 := fun x q =>
  x ⟨q.val % 4, by omega⟩

private def stale : Row := fun c => if c < 7 then 0 else 0xdeadbeef

private def testLayout : Bool :=
  let r := split49 seed msg 7 stale
  (words 56 r == List.replicate 7 0 ++
    ((List.range 49).reverse.map (fun i => msg (4*i+3)))) &&
    (r 7 == 0x07060504030201c4) && (r 8 == 0x07060504030201c0) &&
    (r 55 == 0x0706050403020104) &&
    (foldOrder r 0 == r 55) && (foldOrder r 48 == r 7) &&
    (foldOrder r 49 == 0) && (foldOrder r 63 == 0)

private def testLeaf : Bool :=
  let b := Compact.Packed.Leaf.leaf (image (split49 seed msg 7 stale))
  (b 0 == 0) && (b 63 == 0) && (b 64 == 0) && (b 119 == 0) &&
    (b 120 == 0xc4) && (b 121 == 0x01) && (b 127 == 0x07) &&
    (b 128 == 0xc0) && (b 504 == 0x04) && (b 511 == 0x07)

-- This phase mixes rows. The second phase has a different offset.
private def phase (stride : Nat) : Phase 8 :=
  layer id (fun q => ⟨(q.val + stride) % 8, by omega⟩)
      (fun _ x y => (x <<< 1) ^^^ y)

private def testOpening : Bool :=
  let qs : List (Fin 8) := [0, 1, 1, 3, 7]
  let phases := [phase 1, phase 2, phase 3]
  let T := chain seed phases
  let want := qs.map (fun q => words 56 (encode T 49 7 msg q))
  (stream T msg (fun _ => stale) [[0, 1, 1], [], [3, 7]] == want) &&
    ([0,1,2,3].all fun k => opened seed phases k msg qs == want) &&
    (opened seed phases 0 msg [] == []) &&
    (words 49 (grouped T 7 msg [1,0,31,4,13]) == words 49 (encode T 49 0 msg 7))

private def testTiling : Bool :=
  (size 128 257 0 == 128) && (size 128 257 1 == 128) &&
    (size 128 257 2 == 1) && (size 128 257 3 == 0) &&
    (locate 128 127 == (0,127)) && (locate 128 128 == (1,0)) &&
    (locate 128 2097151 == (16383,127)) && (Full.taskLog 3 == 11) && (Full.taskLog 99 == 8)

-- A transform which maps zero to a nonzero word invalidates the
-- specialization. This intentionally violates the Zeroes premise.
private def testZeroGuard : Bool :=
  let bad : Transform 4 8 := fun _ _ => 1
  (encode bad 49 7 msg 0 0 == 1) && (split49 bad msg 0 stale 0 == 0)

#guard testLayout
#guard testLeaf
#guard testOpening
#guard testTiling
#guard testZeroGuard
#eval ("layout, leaf, opening, tile, zero-premise counterexample",
  testLayout, testLeaf, testOpening, testTiling, testZeroGuard)

-- Deliberately arbitrary operations on words. This checks scheduling,
-- not an implementation of extension-field multiplication.
private def tags (row j : Nat) := UInt64.ofNat (13 * row + 3 * j + 11)

private def testLead (d rate : Nat) : Bool :=
  let mul := fun (x y : UInt64) => x * y
  let grouped := Octets.lead mul tags d rate msg
  let ordinary := Octets.scalar mul (Octets.table d tags) d rate msg
  (List.range (2^(d+3))).all fun i => grouped i == ordinary i

private def testTable : Bool :=
  let tw := Octets.table 18 tags
  [0,1,12345,262143].all fun b =>
    (List.range 7).all fun k => Octets.radix8 18 tags b k == Octets.ordered tw b k

#guard testLead 1 1
#guard testLead 2 1
#guard testLead 3 2
#guard testTable
#eval ("no early layers, early layers, four replicas, full-depth table",
  testLead 1 1, testLead 2 1, testLead 3 2, testTable)
