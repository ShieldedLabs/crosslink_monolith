import Buckets
import GroupedWiring
import Unrank
import Assurance
import PackedIO
import Folds
import Binding
import Lean
import Tree
import Wots
import Blake3
import Compression
import LinearWires
import HashRounds
import HashSelector
import HashLayers
import FieldWires
import HashBinding
import HashProtocol
import HashSoundness
import HashPacking
import HashLayout
import HashContinuation
import HashStack
import RingMap
import RingBatch
import HashOpening
import RingStack
import MergeAuth
import RosterSpec
import Security
import Encoding
import WhirRows
import Terminal
import WireGuard
import PilotDecoded
import RosterReference
import PilotBridge
import RosterConformance
import RosterExamples
import ApplicationHash
import ApplicationHashVectors
import FlatStatement
import RosterEncoding
import SignatureLayout
import SignatureSpec
import FlatApplication
import FlatWitness
import FlatContract
import FlatRefinement
import FlatGames
import FlatGoals
import SignatureEncoding
import SignatureTree
import SignatureChains
import SignatureSigning
import SignatureCorrectness
import FlatExistence
import RosterCommitment
import SignedQuorum
import FlatAuthority
import HashTranscript
import ApplicationTrace
import SignatureTrace
import FlatTrace
import FlatEndorsement
import WitnessEncoding
import DisclosedVote
import FlatExecution
import FlatBitmap
import FlatMasks
import FlatCoverage
import FlatLog
import Blake3Chunk
import Blake3Agreement
import Blake3Application
import WotsPlacement
import WotsAgreement
import FlatCopies
import FlatMessages
import FlatPublic
import FlatAccountability
import FlatComparison
import FlatSimulation
import FlatRosterComparison

open Lean

-- Check every theorem and definition in the local proof modules, including dependencies.
-- Reject admissions, evaluation oracles and new axioms in the proof chain.
run_cmd do
  let env ← getEnv
  let modules := [
    `FatPointer, `Tree, `Wots, `Blake3, `Recursion, `LinkSumcheck,
    `FlatRoster, `Wiring, `WhirRows, `Security, `Encoding, `LinkSecurity,
    `Terminal, `WireGuard, `Binding, `Folds, `PackedIO, `Assurance,
    `Unrank, `Buckets, `GroupedWiring, `Compression, `LinearWires, `HashRounds, `HashSelector,
    `HashLayers, `FieldWires, `HashBinding, `HashProtocol, `HashSoundness, `HashPacking, `HashLayout,
    `HashContinuation, `HashStack, `RingMap, `RingBatch, `HashOpening, `RingStack, `MergeAuth, `RosterSpec,
    `PilotDecoded,
    `RosterReference,
    `PilotBridge,
    `RosterConformance,
    `RosterExamples,
    `ApplicationHash,
    `ApplicationHashVectors,
    `FlatStatement,
    `RosterEncoding,
    `SignatureLayout,
    `SignatureSpec,
    `FlatApplication,
    `FlatWitness,
    `FlatContract,
    `FlatRefinement,
    `FlatGames,
    `FlatGoals,
    `SignatureEncoding,
    `SignatureTree,
    `SignatureChains,
    `SignatureSigning,
    `SignatureCorrectness,
    `FlatExistence,
    `RosterCommitment,
    `SignedQuorum,
    `FlatAuthority,
    `HashTranscript,
    `ApplicationTrace,
    `SignatureTrace,
    `FlatTrace,
    `FlatEndorsement,
    `WitnessEncoding,
    `DisclosedVote,
    `FlatExecution,
    `FlatBitmap,
    `FlatMasks,
    `FlatCoverage,
    `FlatLog,
    `Blake3Chunk,
    `Blake3Agreement,
    `Blake3Application,
    `WotsPlacement,
    `WotsAgreement,
    `FlatCopies,
    `FlatMessages,
    `FlatPublic,
    `FlatAccountability,
    `FlatComparison,
    `FlatSimulation,
    `FlatRosterComparison]
  let allowed := [``propext, ``Classical.choice, ``Quot.sound]
  let mut count : Nat := 0
  for mod in modules do
    let some idx := env.getModuleIdx? mod | throwError "Missing proof module {mod}"
    let before := count
    for info in env.header.moduleData[idx.toNat]!.constants do
      match info with
      | .axiomInfo _ => throwError "Axiom {info.name} in {mod}"
      | .thmInfo _ | .defnInfo _ | .opaqueInfo _ =>
        for a in ← collectAxioms info.name do
          unless allowed.contains a do throwError "Unexpected axiom {a} in {info.name}"
        count := count + 1
      | _ => continue
    if before == count then throwError "No declarations checked in {mod}"
  logInfo m!"Audited modules {String.intercalate " " (modules.map toString)}"
  logInfo m!"Checked axiom dependencies of {count} declarations across {modules.length} modules"
