import Quorum.Step
import Circuit.Export

open Ironwood.R1CS.Circuit

def write (dir name : String) (layout : CircuitLayout) : IO Unit := do
  let c := layout.circuit
  IO.println s!"{name}: words 2^{c.wordLog} packets 2^{c.packetLog} ports 2^{c.portLog} ({c.ports.size}) public {c.publicWords}"
  for g in c.groups do
    IO.println s!"  {g.body.name}: {g.invocations} x {g.body.wordStride} words (used {g.body.usedWords}), {g.body.packets} packets"
  IO.FS.writeBinFile s!"{dir}/{name}.iwk" (Export.encodeKernel layout)

def main (args : List String) : IO Unit := do
  let dir := args.headD "circuits"
  write dir "quorum" Crosslink.Quorum.compiled
  write dir "step" Crosslink.Quorum.stepCompiled
