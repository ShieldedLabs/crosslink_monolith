module
public import RustDispatch.Types

/-!
Bind the two extractions of the configuration and the error enumeration.
The external run operation receives the actual folds, rates and query
slices. The mutable borrow's return passes the updated host unchanged.
-/
@[expose] public section
namespace RustDispatch
open Aeneas Aeneas.Std Result alloc.vec Compact.Portable

def core.mem.drop {T : Type _} (_ : T) : Result Unit := ok ()
def P.Insts.CoreOpsFunctionFnOnceTupleTTuple.call_once {T : Type _}
    (f : T → Result Unit) (x : T) : Result Unit := f x

def typed.VerifierError.WhirShape : Result typed.VerifierError := ok RustNonce.TranscriptVerifierError.WhirShape
abbrev typed.Transcript.checked := RustNonce.transcript.Transcript.impl.checked
abbrev typed.require := RustNonce.require

def error : RustWhirConfig.VerifierError → typed.VerifierError
  | .MultilinearSize => .MultilinearSize
  | .NotPowerOfTwo => .NotPowerOfTwo
  | .ProofExhausted => .ProofExhausted
  | .GrindingNonce => .GrindingNonce
  | .MerkleRootMismatch => .MerkleRootMismatch
  | .ProofNotConsumed => .ProofNotConsumed
  | .GkrLayer n => .GkrLayer n
  | .BusCountZero => .BusCountZero
  | .BytecodeShare => .BytecodeShare
  | .BytecodeValue => .BytecodeValue
  | .TableSumcheckTerminal => .TableSumcheckTerminal
  | .AnnouncedTableSizes => .AnnouncedTableSizes
  | .WhirShape => RustNonce.TranscriptVerifierError.WhirShape
  | .QueryCountLadder => .QueryCountLadder
  | .WhirFinalQuery => .WhirFinalQuery
  | .WhirTerminal => .WhirTerminal
  | .WhirNoTerminalLevel => .WhirNoTerminalLevel
  | .KeccakProduct => .KeccakProduct
  | .KeccakLayer => .KeccakLayer
  | .KeccakOpening => .KeccakOpening
  | .AnnouncedHighLimb => .AnnouncedHighLimb
  | .PcsInverseRate => .PcsInverseRate
  | .CommittedSize => .CommittedSize
  | .StackedClaims => .StackedClaims
  | .BytecodeShape => .BytecodeShape
  | .Blake3 => .Blake3

def cast (cfg : RustWhirConfig.whir.WhirConfig) : whir.WhirConfig :=
  ⟨cfg.log_inv_rates,cfg.folds,cfg.queries⟩

def typed.derive_config (mu rate : Usize) : Result (core.result.Result whir.WhirConfig typed.VerifierError) := do
  let result ← RustWhirConfig.whir.derive_config mu rate
  match result with
  | .Ok cfg => ok (.Ok (cast cfg))
  | .Err e => ok (.Err (error e))

noncomputable def whir.checked.run (h : whir.checked_host.Host) (mu lanes : Usize)
    (target : typed.E) (root : typed.Digest) (folds rates queries : Slice Usize) :
    Result (core.result.Result Unit typed.VerifierError ×
      whir.checked_host.Host × (whir.checked_host.Host → whir.checked_host.Host)) := do
  let state : WhirGlue.State := ⟨h.glued,h.folds,h.transcript⟩
  let (result,new) ← RustChecked.checked.run (WhirGlue.driver h.evaluate_basis) state mu lanes target root
    folds rates queries
  ok (result,⟨new.tape,h.evaluate_basis,new.folds,new.host⟩,id)

end RustDispatch
