import Lean
import FlatProtocol

open Lean

-- Inspect the transitive axiom set of every definition and proof, including helpers.
run_cmd do
  let env ← getEnv
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  for mod in [`FlatProtocol] do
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
    if count == 0 then throwError "No declarations checked in {mod}"
    logInfo m!"{mod} checked {count} declarations"

#check FlatProtocol.roundtrip
#check FlatProtocol.exact_parse
#check FlatProtocol.frame_size
#check FlatProtocol.no_suffix
#check FlatProtocol.call_count
#check FlatProtocol.accepts
#check FlatProtocol.independent
#check FlatProtocol.candidate_format
#check FlatProtocol.candidate_perfect_iff
#check FlatProtocol.Profile.tag_injective
#check FlatProtocol.Profile.config_injective
#check FlatProtocol.Hash.domainInput_eq
#check FlatProtocol.accepted_profile
#check FlatProtocol.pinned_admission
#check FlatProtocol.calls_ordered
#check FlatProtocol.selected_block
#check FlatProtocol.row_width
#check FlatProtocol.trace_padding
#check FlatProtocol.unused_stack_bit
#check FlatProtocol.stride_covers
#check FlatProtocol.unique_replay
#check FlatProtocol.read_front_token
#check FlatProtocol.read_back_token
#check FlatProtocol.root_roundtrip
#check FlatProtocol.scalar_roundtrip
#check FlatProtocol.challenge_roundtrip
#check FlatProtocol.cached_challenge
#check FlatProtocol.Honest.nonce_failure
#check FlatProtocol.Honest.nonce_least
#check FlatProtocol.nonce_read
#check FlatProtocol.nonce_roundtrip
