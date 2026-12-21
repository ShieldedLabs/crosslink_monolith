import SignatureCorrectness

/-!
Offline BLINCS-128 conformance checks on **public test data only**.

* Run `lake env lean --run SigningVectors.lean` from formal/ for short checks.
* Add `--full` to construct the entire 6,656-byte vote signature from scratch.
  The uncached mathematical model evaluates millions of compressions.
* An optional final path can supply the same vote.sig in an isolated build.

Domain outputs and the two top-layer leaf values come from the
[pinned test vectors](https://github.com/ShieldedLabs/blincs-paper/blob/9823330ce6b0c512a507ab623e3b73f7960134cb/blincs_v2_kat.json)
at normative revision 2026-12-10-r2, file SHA-256
f2a8d7e4235166fdfaa677e485e45e3ab5ed11b23de1ea829a4465437a5d6cb3.
The application fixture is pq-fat-pointer/blincs/tests/vote.sig at revision
7cde509b, Git blob 93c8a2ecbb824074d61fce3ae066170c60a0acea.
-/

/- The upstream fixture data is used under LICENSE-MIT from the same pin.

Copyright (c) the Servil Software Factory contributors

Permission is hereby granted, free of charge, to any
person obtaining a copy of this software and associated
documentation files (the "Software"), to deal in the
Software without restriction, including without
limitation the rights to use, copy, modify, merge,
publish, distribute, sublicense, and/or sell copies of
the Software, and to permit persons to whom the Software
is furnished to do so, subject to the following
conditions:

The above copyright notice and this permission notice
shall be included in all copies or substantial portions
of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF
ANY KIND, EXPRESS OR IMPLIED, INCLUDING BUT NOT LIMITED
TO THE WARRANTIES OF MERCHANTABILITY, FITNESS FOR A
PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT
SHALL THE AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY
CLAIM, DAMAGES OR OTHER LIABILITY, WHETHER IN AN ACTION
OF CONTRACT, TORT OR OTHERWISE, ARISING FROM, OUT OF OR
IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER
DEALINGS IN THE SOFTWARE.
-/

namespace SigningVectors
open SignatureSpec SignatureSpec.Signing

private def requireMatch (name : String) (pass : Bool) : IO Unit := do
  unless pass do throw (IO.userError s!"BLINCS signing vector mismatch at {name}")

private def hex (bs : List UInt8) : String :=
  String.ofList (bs.flatMap fun b => [Nat.digitChar (b.toNat / 16), Nat.digitChar (b.toNat % 16)])

private def sequenceBytes (start n : Nat) : Bytes n :=
  ⟨(List.range' start n).map UInt8.ofNat, by simp⟩

-- The published conformance seed and the fixed test-only vote inputs.
private def material : Seed := join (sequenceBytes 42 32) (sequenceBytes 160 32)
private def message : Bytes 32 := sequenceBytes 0 32
private def random : Bytes 32 := ⟨List.replicate 32 0, by simp⟩

private def checkDomain {n : Nat} (a : SignAddress) (counter : Nat)
    (block : Bytes n) (expected : String) (h : n ≤ 64 := by decide) : IO Unit := do
  requireMatch s!"domain {a.tag} counter" (a.counter == counter)
  let result := prf (sequenceBytes 0 32) a block h
  requireMatch s!"domain {a.tag} output" (hex result.val == expected)

private def knownAnswers : IO Unit := do
  let empty : Bytes 0 := ⟨[], rfl⟩
  let block := sequenceBytes 32 32
  checkDomain .saltKey 0x0c0000000000000 block
    "99ea67658adaee14afcb9c372963a1f63ed278dbc3b3a94f76e5248338153e17"
  checkDomain (.forestPair 0x12345678 5 600) 0x100048d159e1658 empty
    "731f6d23bfc8b03f1bf46e0f7f036f46ea8ebb2ffab29e63ec15cfd5d8ad714b"
  checkDomain (.chainPair 1 1000 123 23) 0x20002001f400f77 empty
    "d164957d3a9be6515a2eeeafbaf9fbfb11b6dfb63dd2c977dc86315550b06031"
  checkDomain .subkey 0x300000000000000 block
    "7635fb6835c3ecc3608e18ddd3e0ce667d260f9d8ee5172e04b87e93ac076a44"
  let hSalt := ApplicationHash.keyed (sequenceBytes 0 32).val [0, 128, 255]
  requireMatch "H_SALT" (hex hSalt ==
    "48c200b12b14e46f77a8782ba8e544dced3be3451dc9156c03e2a2771b68590f")
  let subkey := prf (secretPart material) .subkey (publicPart material) (by decide)
  requireMatch "test subkey" (hex subkey.val ==
    "00809738fe092c1f328ac2097c4ddab6729638c46e806befb87fd2bbfda23581")
  requireMatch "leaf 0" (hex (wotsPublicKey material 2 0 0).val == "f3025ad3886386d2f266cb5bcc1de0d0")
  requireMatch "leaf 1" (hex (wotsPublicKey material 2 0 1).val == "8227d7f6e72a1ada06479a310f1d82db")

/-- Check the selected values and short paths using the published signature
    to supply the intervening roots. The full mode derives these independently. -/
private def shortVote (sig : Signature) : IO Unit := do
  let p := publicPart material
  let r := deriveSalt material message random
  requireMatch "vote salt" (r.val == (salt sig).val)
  let selected := parse (messageDigest p r message (by decide))
  let j := selected.slot
  for i in List.finRange 16 do
    let g := selected.leaf i
    requireMatch "FORS disclosure" ((forestSecret material j i g).val ==
      (Piece.read sig (.fors i 0)).val)
    for step in (List.finRange 11).take 4 do
      let got := (forestTree material j i).sibling g step
      requireMatch "FORS sibling" (got.val == (Piece.read sig (.fors i step.succ)).val)
  let mut root := forsRoot p sig selected
  for l in List.finRange 3 do
    let elements := wotsElements material j l root
    for c in List.finRange 64 do
      let actual := Piece.read sig (.ht l ⟨c.val, by omega⟩)
      requireMatch "WOTS-MT element" ((elements c).val == actual.val)
    for step in (List.finRange (height l)).take 2 do
      let got := (layerTree material l (treeAt j l)).sibling (leafAt j l) step
      let actual := Piece.read sig (.ht l ⟨64 + step.val, by omega⟩)
      requireMatch "hypertree sibling" (got.val == actual.val)
    root := layerRoot p sig j l root
  requireMatch "public root" (hex root.val == "6f0a0da6f408a013220ab7bbba9c00bb")

private def fullVote (expected : Signature) : IO Unit := do
  IO.println "Constructing the public vote signature in Lean"
  let generated := signature material message random
  requireMatch "all 6656 bytes" (generated.val == expected.val)
  let root : List UInt8 :=
    [0x6f, 0x0a, 0x0d, 0xa6, 0xf4, 0x08, 0xa0, 0x13,
     0x22, 0x0a, 0xb7, 0xbb, 0xba, 0x9c, 0x00, 0xbb]
  let key := (publicPart material).val ++ root
  requireMatch "generated signature validity" (valid key message.val generated.val)
  IO.println "All 6656 bytes matched and the generated signature verified"

def run (path : System.FilePath) (full : Bool) : IO Unit := do
  let raw := (← IO.FS.readBinFile path).toList
  if h : raw.length = 6656 then
    let sig : Signature := ⟨raw, h⟩
    knownAnswers
    shortVote sig
    IO.println "BLINCS-128 signing domains, leaves, vote disclosures and sampled paths matched"
    if full then fullVote sig
  else throw (IO.userError "expected a 6656-byte public vote fixture")

end SigningVectors

def main (args : List String) : IO Unit := do
  let fixture := "../blincs/tests/vote.sig"
  match args with
  | [] => SigningVectors.run fixture false
  | ["--full"] => SigningVectors.run fixture true
  | [path] => SigningVectors.run path false
  | ["--full", path] => SigningVectors.run path true
  | _ => throw (IO.userError "usage: lean --run SigningVectors.lean [--full] [vote.sig]")
