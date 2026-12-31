module
public import RustField.Types
@[expose] public section
open Aeneas Aeneas.Std
/-- Rust's u64::reverse_bits as bitvector reversal. -/
@[rust_fun "core::num::{u64}::reverse_bits"]
def core.num.U64.reverse_bits (x : Std.U64) : Result Std.U64 :=
  .ok ⟨x.bv.reverse⟩
