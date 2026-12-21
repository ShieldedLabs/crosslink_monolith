module

public import RecTokens
public import RecWires

/-!
# Rows and absent siblings on the standalone byte wire

One physical row per distinct query. At each depth only missing
siblings are carried, in order. All omitted words in a row are zero.
-/

@[expose] public section
namespace RecursiveV3.Openings
open FlatSpec Circuit Sparse FatPointer.Blake3 FatPointer.MergeAuth

def order (qs : List Nat) := qs.toFinset.sort (· ≤ ·)

theorem ordered (qs : List Nat) : (order qs).Pairwise (· < ·) :=
  (Finset.sortedLT_sort _).pairwise

@[simp] theorem order_length (qs : List Nat) : (order qs).length = qs.toFinset.card :=
  Finset.length_sort ..

@[simp] theorem order_mem {i : Nat} {qs : List Nat} : i ∈ order qs ↔ i ∈ qs := by
  simp [order]

/-- Each active parent has at least one active child. -/
def absent (qs : List Nat) (p : Nat) : List Nat :=
  if 2*p ∈ qs then (if 2*p+1 ∈ qs then [] else [2*p+1]) else [2*p]

def holes (qs : List Nat) := (order (parents qs)).flatMap (absent qs)

theorem absent_mem {qs : List Nat} {p : Nat} (hp : p ∈ parents qs) (i : Nat) :
    i ∈ absent qs p ↔ i/2 = p ∧ i ∉ qs := by
  obtain ⟨q, hq, div⟩ := parent_mem.mp hp
  have choice : 2*p ∈ qs ∨ 2*p+1 ∈ qs := by
    rcases (show q = 2*p ∨ q = 2*p+1 by omega) with rfl | rfl
    · exact .inl hq
    · exact .inr hq
  constructor
  · unfold absent
    split
    · split
      · simp
      · simp only [List.mem_singleton]
        rintro rfl
        exact ⟨by omega, ‹_›⟩
    · simp only [List.mem_singleton]
      rintro rfl
      exact ⟨by omega, ‹_›⟩
  · rintro ⟨e, miss⟩
    rcases (show i = 2*p ∨ i = 2*p+1 by omega) with rfl | rfl
    · simp [absent, miss]
    · simp [absent, miss, choice.resolve_right miss]

theorem holes_mem {qs : List Nat} {i : Nat} :
    i ∈ holes qs ↔ i/2 ∈ parents qs ∧ i ∉ qs := by
  constructor
  · intro hi
    obtain ⟨p, hp, h⟩ := List.mem_flatMap.mp hi
    have a := order_mem.mp hp
    obtain ⟨e, miss⟩ := (absent_mem a i).mp h
    exact ⟨e.symm ▸ a, miss⟩
  · rintro ⟨hp, miss⟩
    exact List.mem_flatMap.mpr ⟨_, order_mem.mpr hp, (absent_mem hp i).mpr ⟨rfl, miss⟩⟩

theorem holes_ordered (qs : List Nat) : (holes qs).Pairwise (· < ·) := by
  apply List.pairwise_flatMap.mpr
  constructor
  · intro p _
    unfold absent
    split <;> try split
    all_goals simp
  · apply (ordered (parents qs)).imp
    intro a b lt i hi j hj
    have range (p x : Nat) (h : x ∈ absent qs p) : x/2 = p := by
      unfold absent at h
      split at h <;> try split at h
      all_goals simp at h
      all_goals omega
    have := range a i hi
    have := range b j hj
    omega

theorem holes_bound (qs : List Nat) : (holes qs).length ≤ (parents qs).toFinset.card := by
  rw [holes, ← order_length]
  generalize order (parents qs) = ps
  induction ps with
  | nil => simp
  | cons p ps ih =>
    rw [List.flatMap_cons, List.length_append, List.length_cons]
    have one : (absent qs p).length ≤ 1 := by
      unfold absent
      split <;> try split
      all_goals simp
    omega

theorem words_fit (m : Message) (x : Nat) (h : x ∈ words m) : x < 256^8 := by
  obtain ⟨i, rfl⟩ := List.mem_ofFn.mp h
  have lo := (m[2*i.val]'(by omega)).isLt
  have hi := (m[2*i.val+1]'(by omega)).isLt
  omega

theorem words_injective : Function.Injective words := by
  intro x y h
  have eq := List.ofFn_injective h
  have pair (k : Nat) (hk : k < 8) :
      (x[2*k]'(by omega)) = (y[2*k]'(by omega)) ∧
      (x[2*k+1]'(by omega)) = (y[2*k+1]'(by omega)) := by
    have e := congrFun eq ⟨k,hk⟩
    dsimp at e
    have := (x[2*k]'(by omega)).isLt
    have := (y[2*k]'(by omega)).isLt
    constructor <;> apply BitVec.eq_of_toNat_eq <;> omega
  apply Vector.ext
  intro i hi
  obtain ⟨a,b⟩ := pair (i/2) (by omega)
  rcases (show i = 2*(i/2) ∨ i = 2*(i/2)+1 by omega) with he | he
  · conv_lhs => arg 2; rw [he]
    conv_rhs => arg 2; rw [he]
    exact a
  · conv_lhs => arg 2; rw [he]
    conv_rhs => arg 2; rw [he]
    exact b

variable {K : Type}

def payload (q : Query K) (r : Row) :=
  ((image q r).flatMap words).drop q.padding

def rowBytes (q : Query K) (r : Row) : Bytes :=
  (payload q r).flatMap (littleEndian 8)

def restoreRow (q : Query K) (bs : Bytes) : Option (List Nat) := do
  let row ← Tokens.unpack 8 q.used bs
  return List.replicate q.padding 0 ++ row

theorem payload_length {q : Query K} {r : Row} (shape : q.Shape) (full : Full q r) :
    (payload q r).length = q.used := by
  rw [payload, List.length_drop, words_length, full.1, Query.padding]
  have := shape.2.1
  omega

theorem row_size {q : Query K} {r : Row} (shape : q.Shape) (full : Full q r) :
    (rowBytes q r).length = 8*q.used := by
  rw [rowBytes, Tokens.words_length, payload_length shape full]

theorem row_roundtrip {q : Query K} {r : Row} (shape : q.Shape) (full : Full q r) :
    restoreRow q (rowBytes q r) = some ((image q r).flatMap words) := by
  have ok : ∀ x ∈ payload q r, x < 256^8 := by
    intro x hx
    obtain ⟨m, _, h⟩ := List.mem_flatMap.mp (List.mem_of_mem_drop hx)
    exact words_fit m x h
  have h := Tokens.unpack_words 8 _ ok
  rw [payload_length shape full] at h
  simp [restoreRow, rowBytes, h]
  rw [← full.2, payload, List.take_append_drop]

theorem row_unique {q : Query K} {x y : Row} (shape : q.Shape)
    (a : Full q x) (b : Full q y) (e : rowBytes q x = rowBytes q y) : x = y := by
  have eq := row_roundtrip shape a
  rw [e, row_roundtrip shape b] at eq
  have same := FatPointer.Encoding.uniform_inj (by decide : 0 < 8) words_len
    words_injective (Option.some.inj eq)
  cases x; cases y
  simpa [image, Row.active] using same.symm

def digestBytes (d : Digest) : Bytes :=
  (d.toList.map BitVec.toNat).flatMap (littleEndian 4)

theorem digest_size (d : Digest) : (digestBytes d).length = 32 := by
  rw [digestBytes, Tokens.words_length, List.length_map, Vector.length_toList]

theorem digest_roundtrip (d : Digest) :
    Tokens.unpack 4 8 (digestBytes d) = some (d.toList.map BitVec.toNat) := by
  have ok : ∀ x ∈ d.toList.map BitVec.toNat, x < 256^4 := by
    intro x h
    obtain ⟨a, _, rfl⟩ := List.mem_map.mp h
    exact a.isLt
  simpa [digestBytes] using Tokens.unpack_words 4 _ ok

end RecursiveV3.Openings
