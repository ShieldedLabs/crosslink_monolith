import MergeAuth

open FatPointer FatPointer.Blake3 FatPointer.MergeAuth

-- Zero-padded public domain keys shared with proof-hash/src/lib.rs.
def leafKey : Digest :=
  #v[0x736f7243, 0x6e696c73, 0x33762f6b, 0x4948572f, 0x656c2f52, 0x6661, 0, 0]
def nodeKey : Digest :=
  #v[0x736f7243, 0x6e696c73, 0x33762f6b, 0x4948572f, 0x6f6e2f52, 0x6564, 0, 0]

def wordAt (i : Nat) : Word := BitVec.ofNat 32 ((i+1) * 0x9e3779b9)
def limbAt (i : Nat) : Encoding.Limb :=
  ⟨((i+1) * 0x9e3779b97f4a7c15) % (2^64), Nat.mod_lt _ (by decide)⟩
def slotAt (i : Nat) : Encoding.Word := (limbAt (3*i),limbAt (3*i+1),limbAt (3*i+2))

def showDigest (d : Digest) : String :=
  String.intercalate "," (d.toList.map fun w => toString w.toNat)

def main : IO Unit := do
  for (n, skip, i) in [(6, 0, 3), (8, 0, 0), (8, 1, 7), (8, 3, 2), (8, 7, 5)] do
    let blocks : List Message := (List.range n).map fun j =>
      Vector.ofFn fun k => if j < skip then 0 else wordAt (16*j + k.val)
    let siblings : List Digest := (List.range 3).map fun j =>
      Vector.ofFn fun k => wordAt (128 + j*8 + k.val)
    let leaf := chain leafKey true blocks
    let root := climb nodeKey i leaf siblings
    let encoded := batchBytes ((List.range (n - 3)).map slotAt)
    let slots := String.intercalate "," (encoded.map fun b => toString b.val)
    IO.println s!"{n}\t{skip}\t{i}\t{showDigest leaf}\t{showDigest root}\t{slots}"
