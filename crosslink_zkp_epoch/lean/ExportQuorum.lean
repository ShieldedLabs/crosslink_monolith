import Quorum.Certificate
import Circuit.Export

open Ironwood.R1CS.Circuit

def main (args : List String) : IO Unit := do
  let path := args.headD "circuits/quorum.iwk"
  let layout := Crosslink.Quorum.compiled
  let c := layout.circuit
  IO.println s!"words 2^{c.wordLog} packets 2^{c.packetLog} ports 2^{c.portLog} ({c.ports.size}) public {c.publicWords}"
  for g in c.groups do
    IO.println s!"{g.body.name}: {g.invocations} x {g.body.wordStride} words (used {g.body.usedWords}), {g.body.packets} packets"
  IO.FS.writeBinFile path (Export.encodeKernel layout)
