module
public import RustField.Unit

/-! The field module is the same pinned source as the independent
    arithmetic extraction. K contains exactly one native u64. -/
@[expose] public section
namespace RustCheckedRows.field
abbrev E := RustField.field.E
abbrev K := Aeneas.Std.U64
end RustCheckedRows.field
