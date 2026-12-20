module

public import FlatWitness

/-!
# Canonical bytes of a disclosed application witness

An auxiliary interchange for the existing signed test files. A parser
succeeds exactly on one encoded value followed by the returned suffix.
Reading the entire file also requires the suffix to be empty. The
raw signatures are present in full. This is independent of certificate
parsing, the provisional roster-prefix format and the compact verifier.
-/

@[expose] public section
namespace FlatSpec.Disclosed

/-- A deterministic prefix decoder, its encoder and the exact byte law.
    This law includes completeness, uniqueness and absence of skipped bytes. -/
structure Codec (α : Type) where
  encode : α → Bytes
  read : Bytes → Option (α × Bytes)
  law : ∀ data a rest, read data = some (a, rest) ↔ data = encode a ++ rest

namespace Codec
variable {α β : Type}

theorem injective (c : Codec α) : Function.Injective c.encode := by
  intro a b same
  have h := (c.law (c.encode a ++ []) a []).mpr rfl
  have g := (c.law (c.encode a ++ []) b []).mpr (by rw [same])
  exact congrArg Prod.fst (Option.some.inj (h.symm.trans g))

def complete (c : Codec α) (data : Bytes) : Option α :=
  match c.read data with
  | some (x, []) => some x
  | _ => none

theorem complete_iff (c : Codec α) (data : Bytes) (a : α) :
    c.complete data = some a ↔ data = c.encode a := by
  have e := c.law data a []
  rw [List.append_nil] at e
  rw [← e]
  unfold complete
  cases c.read data with
  | none => simp
  | some pair =>
    rcases pair with ⟨b, rest⟩
    cases rest <;> simp

/-- Split a fixed-size field without traversing the rest of a large batch. -/
def field {n : Nat} (wire : α ≃ Octets n) : Codec α where
  encode a := (wire a).val
  read data :=
    if h : (data.take n).length = n then
      some (wire.symm ⟨data.take n, h⟩, data.drop n)
    else none
  law data a rest := by
    constructor
    · split
      · intro hit
        obtain ⟨value, suffix⟩ := Prod.mk.inj (Option.some.inj hit)
        have chunk : data.take n = (wire a).val := congrArg Subtype.val (wire.symm_apply_eq.mp value)
        rw [← chunk, ← suffix, List.take_append_drop]
      · simp
    · rintro rfl
      have len := (wire a).property
      have take : ((wire a).val ++ rest).take n = (wire a).val := by
        simpa only [len] using (List.take_left (l₁ := (wire a).val) (l₂ := rest))
      have drop : ((wire a).val ++ rest).drop n = rest := by
        simpa only [len] using (List.drop_left (l₁ := (wire a).val) (l₂ := rest))
      simp [take, drop, len]

def strip (marker data : Bytes) : Option Bytes :=
  if data.take marker.length = marker then some (data.drop marker.length) else none

theorem strip_iff (marker data rest : Bytes) :
    strip marker data = some rest ↔ data = marker ++ rest := by
  constructor
  · unfold strip
    split
    · rename_i h
      intro same
      simpa only [h, Option.some.inj same] using (List.take_append_drop marker.length data).symm
    · simp
  · rintro rfl
    simp [strip]

def marked (marker : Bytes) (c : Codec α) : Codec α where
  encode a := marker ++ c.encode a
  read data := (strip marker data).bind c.read
  law data a rest := by
    simp [Option.bind_eq_some_iff, strip_iff, c.law]

def via (c : Codec α) (e : β ≃ α) : Codec β where
  encode b := c.encode (e b)
  read data := (c.read data).map fun r => (e.symm r.1, r.2)
  law data b rest := by
    simp [Option.map_eq_some_iff, Prod.exists, e.symm_apply_eq, c.law]

def pair (a : Codec α) (b : Codec β) : Codec (α × β) where
  encode r := a.encode r.1 ++ b.encode r.2
  read data := do
    let (x, xs) ← a.read data
    let (y, ys) ← b.read xs
    return ((x, y), ys)
  law data r rest := by
    rcases r with ⟨x,y⟩
    simp [Option.bind_eq_some_iff, Prod.exists, a.law, b.law, pure]

def optional (c : Codec α) : Codec (Option α) where
  encode
    | none => [0]
    | some a => 1 :: c.encode a
  read
    | [] => none
    | tag :: data =>
      if tag = 0 then some (none, data)
      else if tag = 1 then (c.read data).map fun r => (some r.1, r.2)
      else none
  law data a rest := by
    cases data with
    | nil => cases a <;> simp
    | cons tag xs =>
      by_cases zero : tag = 0
      · subst tag
        cases a <;> simp
      by_cases one : tag = 1
      · subst tag
        cases a <;> simp [Option.map_eq_some_iff, Prod.exists, c.law]
      · cases a <;> simp [zero, one]

/-- A direct tuple split for execution. The standard dependent Fin.cases
    uses induction, which can evaluate the earlier entries recursively
    each time a later row is requested. Here every row has the same type. -/
def splitRow (n : Nat) (α : Type) : (Fin (n+1) → α) ≃ α × (Fin n → α) where
  toFun f := (f 0, fun i => f i.succ)
  invFun r i :=
    match i with
    | ⟨0, _⟩ => r.1
    | ⟨j+1, hj⟩ => r.2 ⟨j, Nat.lt_of_succ_lt_succ hj⟩
  left_inv f := by
    funext i
    rcases i with ⟨_|i, _⟩ <;> rfl
  right_inv _ := rfl

theorem splitRow_eq (n : Nat) (α : Type) :
    splitRow n α = (Fin.consEquiv fun _ => α).symm := by
  apply Equiv.ext
  intro f
  rfl

def vector (c : Codec α) : (n : Nat) → Codec (Fin n → α)
  | 0 =>
    { encode := fun _ => []
      read := fun data => some (Fin.elim0, data)
      law := by
        intro data f rest
        simp [Subsingleton.elim (fun i : Fin 0 => Fin.elim0 i) f] }
  | n+1 => (c.pair (c.vector n)).via (splitRow n α)

theorem vector_encoding (c : Codec α) {n : Nat} (f : Fin n → α) :
    (c.vector n).encode f = (List.ofFn fun i => c.encode (f i)).flatten := by
  induction n with
  | zero => simp [vector]
  | succ n ih =>
    rw [vector]
    change c.encode (f 0) ++ (c.vector n).encode (fun i => f i.succ) = _
    rw [ih, List.ofFn_succ (f := fun i => c.encode (f i)), List.flatten_cons]

theorem vector_length (c : Codec α) {n : Nat} (f : Fin n → α) :
    ((c.vector n).encode f).length = ∑ i, (c.encode (f i)).length := by
  rw [vector_encoding, List.length_flatten, List.map_ofFn, List.sum_ofFn]
  rfl

end Codec

end FlatSpec.Disclosed
