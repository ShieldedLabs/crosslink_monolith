import ReadCapture

open Compact FlatSpec FlatContract FlatProtocol
open Compact.Portable

/- Diagnostic encoding only. The production proof format is unchanged. -/
def packPath (p : MerkleFrontier.Path) : Bytes :=
  littleEndian 8 p.leafIndex ++ littleEndian 8 p.leaf.length ++
    p.leaf.flatMap (littleEndian 8) ++ littleEndian 8 p.siblings.length ++ p.siblings.flatten

def packRead (r : ReadStore.Contents) : ByteArray :=
  ByteArray.mk (littleEndian 8 r.scalars.length ++ r.scalars.flatMap (littleEndian 24) ++
    littleEndian 8 r.openings.length ++ r.openings.flatMap (fun queries =>
      littleEndian 8 queries.length ++ queries.flatMap packPath)).toArray

def inspectRead (st packet : Bytes) : Option ReadStore.Contents := do
  let data ← Compact.unframe packet
  let (rows, hints, tail) ← RosterReference.admit st data
  let events ← readEvents st rows hints tail
  ReadStore.capture tail events

def main (args : List String) : IO Unit := do
  let [fixtures, out, stem] := args | throw (IO.userError "expected fixtures output stem")
  let dir := System.FilePath.mk fixtures
  let st := (← IO.FS.readBinFile (dir / (stem ++ ".public"))).data.toList
  let packet := (← IO.FS.readBinFile (dir / (stem ++ ".v5"))).data.toList
  let some r := inspectRead st packet | throw (IO.userError s!"failed capture {stem}")
  let result := packRead r
  IO.FS.writeBinFile (System.FilePath.mk out / (stem ++ ".record")) result
  IO.println s!"{stem}\t{r.scalars.length}\t{r.openings.length}\t{result.size}"
