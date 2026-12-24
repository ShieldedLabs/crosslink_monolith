module
public import RustPaths

/-! Use the same concrete path vector element as the independent paths extraction. -/
@[expose] public section
namespace RustInstance
abbrev v5.paths.Path := RustPaths.Path
end RustInstance
