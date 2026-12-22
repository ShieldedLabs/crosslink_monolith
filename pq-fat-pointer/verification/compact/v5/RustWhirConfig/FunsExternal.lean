module
public import RustWhirConfig.Types
public import RustWhirLookup.Funs
public import RustWhirTable

/- Bind the lifted shared argument to the original table initializer. -/
@[expose] public section
open Aeneas Aeneas.Std
namespace RustWhirConfig

def whir.whir_queries (mu rate : Usize) : Result (Option (Slice Usize)) :=
  RustWhirLookup.whir.whir_queries mu rate RustWhirTable.whir.WHIR_QUERIES

end RustWhirConfig
