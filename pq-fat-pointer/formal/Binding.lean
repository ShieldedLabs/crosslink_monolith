module

public import Recursion
public import Encoding
public import Mathlib.Data.List.OfFn

@[expose] public section

/-!
Both sides use a fixed arity and point dimension. The boundary contains
the eight header cells and the target. Field values use a canonical
three-limb representation. Keccak is a parameter throughout.
-/
namespace FatPointer.Binding
open FatPointer.Recursive FatPointer.Encoding

variable {n mu : ℕ} {S R F W P : Type}
variable (encode : F → Word) (keccak : List Byte → Digest)

abbrev Entry (mu : ℕ) (F : Type) := Record (Header × F) (Fin mu → F) F

def wire (a : Entry mu F) : Boundary :=
  ⟨a.boundary.1, encode a.boundary.2, encode a.weight, List.ofFn (fun i => encode (a.point i))⟩

theorem child_inj (inj : Function.Injective encode) :
    Function.Injective (fun a : Entry mu F => native (wire encode a)) := by
  rintro ⟨⟨h,t⟩,x,w⟩ ⟨⟨h',t'⟩,x',w'⟩ eq
  have e := native_inj (by simp [wire]) eq
  simp only [wire, Boundary.mk.injEq, List.ofFn_inj] at e
  obtain ⟨rfl,ht,hw,hx⟩ := e
  have he : x = x' := funext fun i => inj (congrFun hx i)
  rw [inj ht, inj hw, he]

variable (m : Model n S R (Header × F) (Fin mu → F) F W P Digest)

/-- Keep the reduction, opening and VM predicates, specifying both hash inputs. -/
def model : Model n S R (Header × F) (Fin mu → F) F W P Digest :=
  { m with
    childHash := fun a => keccak (native (wire encode a))
    listHash := fun ds => keccak (ordered (List.ofFn ds)) }

def inputs (serialize : Boundary → List Byte) (a : Fin n → Entry mu F) :=
  List.ofFn fun i => keccak (serialize (wire encode (a i)))

theorem guest_agrees (a : Fin n → Entry mu F) :
    orderedGuest (inputs encode keccak guest a) = ordered (inputs encode keccak native a) := by
  simp only [ordered_eq, inputs, guest_eq_native]

def Collision (u v : List Byte) : Prop := u ≠ v ∧ keccak u = keccak v

/-- Identify the actual colliding inputs, native on the left and guest
on the right. The child case identifies a single common slot. -/
theorem mismatch_collision (inj : Function.Injective encode) {a b : Fin n → Entry mu F}
    (bad : Mismatch (model encode keccak m) a b) :
    Collision keccak (ordered (inputs encode keccak native a))
      (orderedGuest (inputs encode keccak guest b)) ∨
    ∃ i, Collision keccak (native (wire encode (a i))) (guest (wire encode (b i))) := by
  rcases bad with ⟨diff, eq⟩ | ⟨i, diff, eq⟩
  · rw [guest_agrees]
    exact .inl ⟨fun h => diff (List.ofFn_injective (ordered_inj h)), eq⟩
  · right
    refine ⟨i, ?_⟩
    rw [guest_eq_native]
    exact ⟨fun h => diff (child_inj encode inj h), eq⟩

end FatPointer.Binding
