module
public import GkrLayer.LayerProof
public import Reduction.Weights
@[expose] public section
namespace RustStackIntro
abbrev ops.F192 := RustReduction.ops.F192
abbrev ops.Reduction := RustReduction.Reduction
abbrev ops.Transcript := RustGkrLayer.ops.Transcript
abbrev ops.VerifierError := RustGkrLayer.ops.VerifierError
abbrev ops.RoundError := RustReduction.RoundError
end RustStackIntro
