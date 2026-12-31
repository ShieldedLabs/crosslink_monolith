module
public import RustInstance.Types
public import Legacy.RustWalk.Types
public import Legacy.RustNonce.Types

/-! Concrete carriers from the first-pass and constructor translations. -/
@[expose] public section
namespace RustEquations

abbrev typed.Read := RustNonce.transcript.Read
abbrev typed.Instance := RustInstance.Instance
abbrev typed.Statement := RustInstance.statement.Statement
abbrev typed.Error := RustInstance.typed.Error
abbrev typed.WalkError := RustWalk.CallerError

end RustEquations
