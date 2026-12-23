module
public import RustCheckedClaims.Types
public import RustCheckedVectors.Funs
public import RustCheckedDomain.Funs

/-! Link all three external callees to their separate translations.
    Repacking preserves the field order and the slice length. -/
@[expose] public section
namespace RustCheckedClaims
open Aeneas Aeneas.Std Result

def checked_vectors.suffix := RustCheckedVectors.checked_vectors.suffix
def checked_vectors.claim_eq := RustCheckedVectors.checked_vectors.claim_eq

def asDomain (xs : Slice field.E) : Slice RustCheckedDomain.field.E :=
  Slice.from (xs.val.map RustCheckedDomain.pack) (by rw [List.length_map]; exact xs.property)

def checked_domain.induced_weight (mu : Usize) (qs : Slice U64) (ws pt : Slice field.E) :
    Result field.E := do
  let y ← RustCheckedDomain.checked_domain.induced_weight mu qs (asDomain ws) (asDomain pt)
  ok (RustCheckedDomain.unpack y)

end RustCheckedClaims
