module
public import Aeneas
@[expose] public section
open Aeneas Aeneas.Std
set_option linter.style.nameCheck false
structure core.core_arch.x86.__m256i where
  w0 : U64
  w1 : U64
  w2 : U64
  w3 : U64
