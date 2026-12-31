module
public import WhirReplay
public import WhirFold
public import WhirStructural
public import WhirEntry
public import WhirFinal
public import NativeOutcomes
public import NativeEquations
public import NativeEntry
public import NativeOpeningLaw
public import NativeSecond
public import NativeInitialExit
public import WhirGlue
public import NativeCaller

public import FullParent
public import NativeSchedule
public import ReaderBatch
public import MerkleBounds
public import ReadCapture
public import ReadLogs
public import ReaderSamples
public import FrontReader
public import FrontOod
public import RootHistory
public import MerkleRebuild
public import NativeClimb
public import NativeWalk
public import NativeBack
public import NativeFirst
public import NativeLeafHash
public import RelayTape
public import Blake3Application
public import FlatPublicView

/-!
Versioned input sizes for 64-bit stakes. The estimate below evaluates the
specified accounting formula. Bounding every possible output of the prover
by that formula remains a separate completeness obligation.
-/

@[expose] public section
namespace Compact.Wide
open FlatSpec FlatProtocol

theorem marker_bytes : marker = [67, 70, 80, 5, 1, 1, 0, 0] := rfl

theorem roster_row (m : Member) :
    (memberWire m).val = m.key.val ++ littleEndian 8 m.stake.val := rfl

theorem sums {s : Statement} {r : Roster s} (h : Admissible s r) :
    signedStake r ≤ totalStake r ∧ totalStake r < 2^74 ∧
    2 * totalStake r < 2^76 ∧ 3 * signedStake r < 2^76 ∧
    3 * signedStake r < 2^128 := by
  obtain ⟨a, b, _, _⟩ := h.bounds
  omega

theorem region (n k : Nat) (lo : 1 ≤ k) (hi : k ≤ n) (cap : n ≤ 1024) :
    136 ≤ 56 * n + 80 * k ∧ 56 * n + 80 * k ≤ 139264 ∧
    12 + 56 * n + 80 * k < 1048576 := by omega

theorem explicit_rosters (n children : Nat) (len : n ≤ 1024) (arity : children ≤ 8) :
    (children - 1) * (56 * n) ≤ 401408 := by
  exact Nat.mul_le_mul (by omega : children - 1 ≤ 7) (by omega : 56 * n ≤ 57344)

set_option maxRecDepth 8000 in
set_option maxHeartbeats 1000000 in
theorem estimate_full : estimate 1024 1024 = 537212 ∧ estimate 1024 1024 ≤ cap := by
  decide +kernel

end Compact.Wide
