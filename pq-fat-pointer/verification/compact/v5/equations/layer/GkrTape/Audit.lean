import Lean
import GkrTape.Reference

open Lean

-- Inspect all definitions including generated and private helpers.
run_cmd do
  let env ← getEnv
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  let modules := [`GkrTape.TypesExternal,`GkrTape.Types,`GkrTape.FunsExternal,`GkrTape.Funs,`GkrTape.Physical,`GkrTape.Plan,`GkrTape.Reference]
  for mod in modules do
    let some idx := env.getModuleIdx? mod | throwError "Missing module {mod}"
    let mut count : Nat := 0
    for info in env.header.moduleData[idx.toNat]!.constants do
      match info with
      | .axiomInfo _ => throwError "Axiom {info.name} in {mod}"
      | .thmInfo _ | .defnInfo _ | .opaqueInfo _ =>
        for a in ← collectAxioms info.name do
          unless allowed.contains a do throwError "Unexpected axiom {a} in {info.name}"
        count := count + 1
      | _ => continue
    if count == 0 then throwError "Empty module {mod}"
    logInfo m!"{mod} checked {count} declarations"

open Compact Compact.Portable



#eval "Physical gate and word rounds on the checked transcript"
#print RustGkrTape.ops.Transcript.next_scalar
#print RustGkrTape.ops.Transcript.sample
#print RustGkrTape.read_layer
#print RustGkrTape.Data
#print RustGkrTape.Data.events
#print RustGkrTape.pieces
#print RustGkrTape.packing
#print RustGkrTape.Cut
#print RustGkrTape.Data.gate
#print RustGkrTape.Data.initial
#print RustGkrTape.Data.terminal
#check RustGkrTape.next
#check RustGkrTape.given
#check RustGkrTape.update
#check RustGkrTape.layer_loop
#check RustGkrTape.layer
#check RustGkrTape.packing_segment
#check RustGkrTape.pieces_segment
#check RustGkrTape.explode
#check RustGkrTape.prepared
#check RustGkrTape.read_layer_events
#check RustGkrTape.read_value_events
#check RustGkrTape.Data.after_calls
#print axioms RustGkrTape.next
#print axioms RustGkrTape.given
#print axioms RustGkrTape.update
#print axioms RustGkrTape.layer_loop
#print axioms RustGkrTape.layer
#print axioms RustGkrTape.packing_segment
#print axioms RustGkrTape.pieces_segment
#print axioms RustGkrTape.explode
#print axioms RustGkrTape.prepared
#print axioms RustGkrTape.read_layer_events
#print axioms RustGkrTape.read_value_events
#print axioms RustGkrTape.Data.after_calls
