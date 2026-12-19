import Encoding

open FatPointer.Encoding

def limbAt (i : Nat) : Limb :=
  ⟨((i+1) * 0x9e3779b97f4a7c15) % (2^64), Nat.mod_lt _ (by decide)⟩

def cellAt (i : Nat) : Cell := (limbAt i, limbAt (i+1))
def wordAt (i : Nat) : Word := (limbAt i, limbAt (i+1), limbAt (i+2))

def main : IO Unit := do
  let head : Header := ⟨(cellAt 0, cellAt 2), limbAt 4,
    (cellAt 5, cellAt 7, cellAt 9, cellAt 11), limbAt 13⟩
  for n in [0, 1, 2, 18, 27] do
    let input : Boundary :=
      ⟨head, wordAt 14, wordAt 17, (List.range n).map fun i => wordAt (20 + 3*i)⟩
    let data := String.intercalate "," ((guest input).map fun b => toString b.val)
    IO.println s!"{n}\t{data}"
