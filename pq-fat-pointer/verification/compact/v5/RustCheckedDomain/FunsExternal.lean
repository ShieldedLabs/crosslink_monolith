module
public import RustCheckedDomain.Types
public import RustField.Unit

/-! RustField supplies the same u64::reverse_bits binding used by clmul.
    These conversions identify the separately generated extension structures
    by their ordered u64 limbs. No arithmetic result is assumed here. -/
@[expose] public section
namespace RustCheckedDomain
def pack (x : ScalarBridge.E) : field.E := ⟨x.c0,x.c1,x.c2⟩
def unpack (x : field.E) : ScalarBridge.E := ⟨x.c0,x.c1,x.c2⟩
end RustCheckedDomain
