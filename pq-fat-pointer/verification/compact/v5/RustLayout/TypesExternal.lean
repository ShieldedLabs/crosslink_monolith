module
public import RustPaths

/-! The signer table uses exactly the type translated for the v5 path reader. -/
@[expose] public section
namespace RustLayout
abbrev v5.paths.Path := RustPaths.Path
end RustLayout
