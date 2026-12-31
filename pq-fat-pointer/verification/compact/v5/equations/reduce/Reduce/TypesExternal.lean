module
public import RustNonce.Funs
public import RustWide.Bridge
public import Ring.Query
public import Batch.Equality
public import StackTape.Run
@[expose] public section
namespace RustReduceStack
abbrev ops.E := ScalarBridge.E
abbrev ops.F := RustWide.field.gf2_64x3.F192
abbrev ops.Transcript := RustNonce.transcript.Transcript
abbrev ops.RingWeight := RustRing.ring_switch_with.closure
end RustReduceStack
