module
public import RustLayout.Types

/-!
Two compiler intrinsics used by the extracted standard-library
next_power_of_two routine, specialized to their only call sites. The
ilog2 boundary follows the nonzero leading-zeros equation and rejects
a zero input. The compiler's representation of Option<NonZeroUsize>
is outside this model.
-/
@[expose] public section
namespace RustLayout
open Aeneas Aeneas.Std Result

def core.intrinsics.saturating_sub (_ : core.marker.Copy Usize) (a b : Usize) : Result Usize :=
  ok (core.num.Usize.saturating_sub a b)

def core.intrinsics.ctlz (_ : core.marker.Copy U64) (a : U64) : Result U32 :=
  ok (core.num.U64.leading_zeros a)

def core.num.Usize.ilog2 (x : Usize) : Result U32 := do
  massert (x ≠ 0#usize)
  let top ← core.num.Usize.BITS - 1#u32
  top - core.num.Usize.leading_zeros x

end RustLayout
