module
public import Aeneas
@[expose] public section
open Aeneas Aeneas.Std
set_option linter.style.nameCheck false
abbrev RustXmm.core.core_arch.x86.__m128i := Std.Array U64 2#usize
