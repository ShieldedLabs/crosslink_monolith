module
public import FullQuorum

/-! Each level checks equality of the ordered pair of hash inputs when
    the two positions share the parent address. Matching entire addresses
    also fixes every leaf word, so repeated occurrences can be serialized
    from one row. This is an equality-of-inputs result. -/
@[expose] public section
namespace Compact.Full.Neighbours

open Compact.Full.Quorum (bit)

structure Compare where
  same : Bool
  greater : Bool

def initial : Compare := ⟨true,false⟩

def advance (s : Compare) (left right : Bool) : Compare :=
  let difference := s.same && (left ^^ right)
  ⟨s.same ^^ difference, s.greater ^^ (difference && left)⟩

def stepGate {F : Type} [Field F] (s : Compare) (left right : Bool) : F × F :=
  let difference := bit s.same * (bit left + bit right)
  (bit s.same + difference,bit s.greater + difference * bit left)

theorem step_agrees {F : Type} [Field F] [CharP F 2] (s : Compare) (left right : Bool) :
    (stepGate s left right : F × F) = (bit (advance s left right).same,bit (advance s left right).greater) := by
  simp only [stepGate,advance,Quorum.xor_bit,Quorum.and_bit]

def run (start : Compare) (bits : List (Bool × Bool)) : Compare :=
  bits.foldl (fun s (l,r) => advance s l r) start

def equalBits (bits : List (Bool × Bool)) : Bool :=
  bits.all fun (l,r) => l == r

def greaterBits : List (Bool × Bool) → Bool
  | [] => false
  | (l,r) :: rest => if l == r then greaterBits rest else l

private theorem done (gt : Bool) (bits : List (Bool × Bool)) :
    run ⟨false,gt⟩ bits = ⟨false,gt⟩ := by
  cases gt <;> induction bits with
  | nil => rfl
  | cons pair rest ih =>
    obtain ⟨x,y⟩ := pair
    simpa [run,List.foldl_cons,advance] using ih

theorem compare_high_first (bits : List (Bool × Bool)) :
    run initial bits = ⟨equalBits bits,greaterBits bits⟩ := by
  induction bits with
  | nil => rfl
  | cons pair rest ih =>
    obtain ⟨x,y⟩ := pair
    cases x <;> cases y
    · exact ih
    · exact done false rest
    · exact done true rest
    · exact ih

variable {F : Type} [Field F] [CharP F 2]

private theorem cancelAdd (x y : F) : x+y = 0 ↔ x = y := by
  have charTwo : (1:F)+1 = 0 := by
    calc
      (1:F)+1 = (2 : Nat) := by norm_num
      _ = 0 := (CharP.cast_eq_zero_iff F 2 2).mpr (dvd_refl 2)
  have self (a : F) : a+a = 0 := by
    calc
      a+a = a*((1:F)+1) := by ring
      _ = 0 := by simp [charTwo]
  constructor
  · intro h
    exact add_right_cancel (h.trans (self y).symm)
  · intro h
    rw [h,self]

theorem guarded_equal (same : Bool) {n : Nat} (a b : Fin n → F) :
    (∀ i, bit same * (a i + b i) = 0) ↔ (same = true → a = b) := by
  cases same
  · simp [bit]
  · simp only [bit,ite_true,one_mul,true_implies,cancelAdd]
    exact ⟨fun h => funext h,fun h i => congrFun h i⟩

-- The two buffers use the same n-word concrete type for every compared
-- pair. The leaf equality is guarded by the state after the final bit.
structure Level (F : Type) where
  bits : Bool × Bool
  pairLeft : Fin 8 → F
  pairRight : Fin 8 → F

def obeys (levels : List (Level F)) : Prop :=
  ∀ i : Fin levels.length,
    let previous := run initial ((levels.take i.val).map Level.bits)
    ∀ j, bit previous.same * (levels[i.val].pairLeft j + levels[i.val].pairRight j) = 0

theorem shared_parent (levels : List (Level F)) (accepted : obeys levels)
    (i : Fin levels.length)
    (equalPrefix : equalBits ((levels.take i.val).map Level.bits) = true) :
    levels[i.val].pairLeft = levels[i.val].pairRight := by
  have h := accepted i
  rw [compare_high_first] at h
  exact ((guarded_equal _ _ _).mp h) equalPrefix

theorem repeated_leaf {n : Nat} (bits : List (Bool × Bool)) (left right : Fin n → F)
    (same : equalBits bits = true)
    (accepted : ∀ i, bit (run initial bits).same * (left i + right i) = 0) :
    left = right := by
  rw [compare_high_first] at accepted
  exact ((guarded_equal _ _ _).mp accepted) same

end Compact.Full.Neighbours
