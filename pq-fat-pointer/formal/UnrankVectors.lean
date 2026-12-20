import Unrank
import WotsPlacement
import FlatStatement

open FatPointer.Wots

/-- Preserve the original TSV exactly. Require the separate placement
equations to accept each vector and reject the variants below. Rotating
the sequence by one preserves every bucket count and the total work. -/
private def checked (v : Nat) : IO (String × Nat) := do
  let bs := FlatSpec.littleEndian 16 v
  let ds := digits v
  unless WotsPlacement.check bs ds do
    throw (IO.userError s!"Placement disagreed for {v}")
  let variants := [
      (bs, ds.drop 1 ++ ds.take 1), (bs, ds.tail), (bs, ds ++ [4]), (bs, 5 :: ds.tail),
      (bs.tail, ds), (bs ++ [0], ds), (FlatSpec.littleEndian 16 (v ^^^ 1), ds)]
  for (source, candidate) in variants do
    if WotsPlacement.check source candidate then
      throw (IO.userError s!"Malformed placement accepted for {v}")
  return (s!"{v}\t{String.join (ds.map toString)}\n", variants.length)

def main (args : List String) : IO Unit := do
  let mut vectors : Array Nat := #[]
  for bit in [0, 1, 56, 57, 58, 63, 64, 91, 92, 93, 115, 116, 117, 127] do
    for v in [2^bit, 2^bit - 1, 2^128 - 1 - 2^bit] do
      vectors := vectors.push v
  vectors := vectors.push (2^128 - 1)
  let mut tsv := ""
  let mut rejected := 0
  for v in vectors do
    let (text, count) ← checked v
    tsv := tsv ++ text
    rejected := rejected + count
  match args with
  | [] => IO.print tsv
  | ["--check", path] =>
    unless tsv = (← IO.FS.readFile path) do
      throw (IO.userError "Lean WOTS-MT placements differ from the Rust comparison file")
    IO.println s!"WOTS-MT placement matched {vectors.size} rows and rejected {rejected} variants"
  | _ => throw (IO.userError "Expected no arguments or --check FILE")
