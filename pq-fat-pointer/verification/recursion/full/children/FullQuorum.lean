module
public import Mathlib.Data.Nat.Basic
public import Mathlib.Algebra.CharP.Defs
public import Mathlib.Algebra.Field.Basic
public import Mathlib.Tactic.Ring
public import Mathlib.Tactic.NormNum

/-! 74-bit stake accumulation and the final strict quorum in the full
    two-child circuit. The first bit in a word is the least significant. -/
@[expose] public section
namespace Compact.Full.Quorum
set_option maxHeartbeats 1400000

def word : List Bool → Nat
  | [] => 0
  | b :: bs => b.toNat + 2 * word bs

theorem word_bound (bs : List Bool) : word bs < 2^bs.length := by
  induction bs with
  | nil => decide
  | cons b bs ih =>
    cases b <;> simp only [word,Bool.toNat_true,Bool.toNat_false,List.length_cons,Nat.pow_succ] <;> omega

@[simp] theorem zeros (n : Nat) : word (List.replicate n false) = 0 := by
  induction n <;> simp [List.replicate_succ,word, *]

@[simp] theorem append_zero (xs : List Bool) : word (xs ++ [false]) = word xs := by
  induction xs <;> simp [word, *]

theorem pad (xs : List Bool) (n : Nat) :
    word (xs ++ List.replicate n false) = word xs := by
  induction xs <;> simp [word, *]

def sumBit (x y carry : Bool) := (x ^^ y) ^^ carry

def carryBit (x y carry : Bool) := carry ^^ ((x ^^ carry) && (y ^^ carry))

def borrowBit (x y borrow : Bool) := borrow ^^ (((!x) ^^ borrow) && (y ^^ borrow))

private theorem add_bit (x y c : Bool) :
    (sumBit x y c).toNat + 2 * (carryBit x y c).toNat = x.toNat + y.toNat + c.toNat := by
  cases x <;> cases y <;> cases c <;> decide

private theorem borrow_bit (x y b : Bool) (left right : Nat) :
    x.toNat + 2*left < y.toNat + 2*right + b.toNat ↔ left < right + (borrowBit x y b).toNat := by
  cases x <;> cases y <;> cases b <;> simp [borrowBit,Bool.toNat] <;> omega

def add : List Bool → List Bool → Bool → List Bool × Bool
  | x :: xs, y :: ys, carry =>
    let (tail,out) := add xs ys (carryBit x y carry)
    (sumBit x y carry :: tail,out)
  | _, _, carry => ([],carry)

def borrow : List Bool → List Bool → Bool → Bool
  | x :: xs, y :: ys,b => borrow xs ys (borrowBit x y b)
  | _, _,b => b

theorem add_exact (xs ys : List Bool) (carry : Bool) (length : ys.length = xs.length) :
    let (out,last) := add xs ys carry
    out.length = xs.length ∧ word out + 2^xs.length * last.toNat = word xs + word ys + carry.toNat := by
  induction xs generalizing ys carry with
  | nil =>
    have empty : ys = [] := List.length_eq_zero_iff.mp length
    subst ys
    simp [word,add]
  | cons x xs ih =>
    cases ys with
    | nil => simp at length
    | cons y ys =>
      have lens : ys.length = xs.length := by simpa using length
      rcases result : add xs ys (carryBit x y carry) with ⟨out,last⟩
      have law := ih ys (carryBit x y carry) lens
      rw [result] at law
      obtain ⟨size,eq⟩ := law
      have one := add_bit x y carry
      simp only [add,result,List.length_cons,word,Nat.pow_succ,size,true_and]
      rw [Nat.mul_assoc,Nat.mul_comm 2 last.toNat,← Nat.mul_assoc]
      omega

theorem borrow_exact (xs ys : List Bool) (b : Bool) (length : ys.length = xs.length) :
    borrow xs ys b = true ↔ word xs < word ys + b.toNat := by
  induction xs generalizing ys b with
  | nil =>
    have empty : ys = [] := List.length_eq_zero_iff.mp length
    subst ys
    cases b <;> decide
  | cons x xs ih =>
    cases ys with
    | nil => simp at length
    | cons y ys =>
      have lens : ys.length = xs.length := by simpa using length
      exact (ih ys _ lens).trans (borrow_bit x y b _ _).symm

/-- The concrete comparator subtracts the 74-bit selected total from twice
    the unselected total, then constrains the final 75th borrow wire to one. -/
theorem comparator (yes no : List Bool) (same : yes.length = no.length) :
    borrow (false :: no) (yes ++ [false]) false = true ↔
      2 * (word yes + word no) < 3 * word yes := by
  rw [borrow_exact _ _ _ (by simp [same]),append_zero]
  simp only [word,Bool.toNat_false,Nat.zero_add,Nat.add_zero]
  omega


abbrev Entry := Bool × List Bool
abbrev Accumulator := List Bool × List Bool

def stake (rows : List Entry) : Nat :=
  (rows.map (word ∘ Prod.snd)).sum

def selectedStake (rows : List Entry) : Nat :=
  (rows.map (fun row => if row.1 then word row.2 else 0)).sum

def unselectedStake (rows : List Entry) : Nat :=
  (rows.map (fun row => if row.1 then 0 else word row.2)).sum

theorem separate_stake (rows : List Entry) :
    selectedStake rows + unselectedStake rows = stake rows := by
  induction rows with
  | nil => rfl
  | cons row rest ih =>
    cases row with
    | mk chosen ws =>
      cases chosen <;> simp [selectedStake,unselectedStake,stake] at ih ⊢ <;> omega

def accumulate : Accumulator → List Entry → Option Accumulator
  | a, [] => some a
  | (yes,no), (chosen,ws) :: xs => do
    guard (word ws ≠ 0)
    let (out,c) := add (if chosen then yes else no) (ws ++ List.replicate 10 false) false
    guard (c = false)
    accumulate (if chosen then (out,no) else (yes,out)) xs

def checks (rows : List Entry) : Bool :=
  match accumulate (List.replicate 74 false,List.replicate 74 false) rows with
  | none => false
  | some (yes,no) => borrow (false::no) (yes ++ [false]) false

private theorem add_weight (acc ws : List Bool) (a : acc.length = 74) (w : ws.length = 64)
    (fits : word acc + word ws < 2^74) :
    ∃ out, add acc (ws ++ List.replicate 10 false) false = (out,false) ∧
      out.length = 74 ∧ word out = word acc + word ws := by
  have same : (ws ++ List.replicate 10 false).length = acc.length := by simp [a,w]
  have h := add_exact acc (ws ++ List.replicate 10 false) false same
  rcases get : add acc (ws ++ List.replicate 10 false) false with ⟨out,c⟩
  rw [get] at h
  obtain ⟨size,eq⟩ := h
  rw [a,pad,Bool.toNat_false,Nat.add_zero] at eq
  have noCarry : c = false := by
    cases c with
    | false => rfl
    | true =>
      rw [Bool.toNat_true,mul_one] at eq
      omega
  subst c
  refine ⟨out,rfl,size.trans a,?_⟩
  simpa using eq

theorem accumulate_exact (rows : List Entry) (yes no : List Bool)
    (widthY : yes.length = 74) (widthN : no.length = 74)
    (widths : ∀ r ∈ rows, r.2.length = 64)
    (capacity : word yes + word no + stake rows < 2^74) :
    match accumulate (yes,no) rows with
    | none => ¬∀ r ∈ rows, word r.2 ≠ 0
    | some (outY,outN) => (∀ r ∈ rows, word r.2 ≠ 0) ∧
      outY.length = 74 ∧ outN.length = 74 ∧
      word outY = word yes + selectedStake rows ∧
      word outN = word no + unselectedStake rows := by
  induction rows generalizing yes no with
  | nil => simp [accumulate,widthY,widthN,selectedStake,unselectedStake]
  | cons row rows ih =>
    obtain ⟨chosen,w⟩ := row
    have bits := widths (chosen,w) (by simp)
    have tail : ∀ r ∈ rows, r.2.length = 64 := fun r h => widths r (by simp [h])
    have size : stake ((chosen,w)::rows) = word w + stake rows := rfl
    rw [size] at capacity
    by_cases pos : word w ≠ 0
    · cases chosen with
      | false =>
        obtain ⟨next,added,nw,nv⟩ := add_weight no w widthN bits (by omega)
        have smaller := ih yes next widthY nw tail (by rw [nv]; omega)
        unfold accumulate
        simp only [Bool.false_eq_true,ite_false]
        rw [added]
        simp [guard,pos]
        cases rest : accumulate (yes,next) rows with
        | none => simpa [rest,pos] using smaller
        | some out =>
          obtain ⟨a,b⟩ := out
          rw [rest] at smaller
          obtain ⟨all,w₁,w₂,v₁,v₂⟩ := smaller
          simp [w₁,w₂,v₁,v₂,nv,selectedStake,unselectedStake,Nat.add_assoc]
          exact ⟨fun bs h => all (false,bs) h,fun bs h => all (true,bs) h⟩
      | true =>
        obtain ⟨next,added,nw,nv⟩ := add_weight yes w widthY bits (by omega)
        have smaller := ih next no nw widthN tail (by rw [nv]; omega)
        unfold accumulate
        simp only [ite_true]
        rw [added]
        simp [guard,pos]
        cases rest : accumulate (next,no) rows with
        | none => simpa [rest,pos] using smaller
        | some out =>
          obtain ⟨a,b⟩ := out
          rw [rest] at smaller
          obtain ⟨all,w₁,w₂,v₁,v₂⟩ := smaller
          simp [w₁,w₂,v₁,v₂,nv,selectedStake,unselectedStake,Nat.add_assoc]
          exact ⟨fun bs h => all (false,bs) h,fun bs h => all (true,bs) h⟩
    · simp [accumulate,pos,guard]

theorem stake_bound (rows : List Entry) (widths : ∀ r ∈ rows, r.2.length = 64) :
    stake rows ≤ rows.length * (2^64-1) := by
  induction rows with
  | nil => simp [stake]
  | cons r rs ih =>
    have one := word_bound r.2
    rw [widths r (by simp)] at one
    have rest := ih fun r h => widths r (by simp [h])
    change word r.2 + stake rs ≤ (rs.length + 1) * (2^64-1)
    rw [Nat.add_mul]
    omega

/-- Each enrolled child obtains its own strict quorum; equality at two
    thirds rejects. Individual stakes range over full u64 values. -/
theorem checks_exact (rows : List Entry) (maxSeats : rows.length ≤ 1024)
    (widths : ∀ r ∈ rows, r.2.length = 64) :
    checks rows = true ↔
      (∀ r ∈ rows, word r.2 ≠ 0) ∧ 2 * stake rows < 3 * selectedStake rows := by
  have limit := stake_bound rows widths
  have cap : stake rows < 2^74 := by omega
  let init := List.replicate 74 false
  have h := accumulate_exact rows init init (by simp [init]) (by simp [init]) widths
    (by simpa only [init,zeros,Nat.zero_add] using cap)
  unfold checks
  change (match accumulate (init,init) rows with
    | none => false
    | some (yes,no) => borrow (false :: no) (yes ++ [false]) false) = true ↔ _
  cases result : accumulate (init,init) rows with
  | none =>
    rw [result] at h
    change ¬(∀ r ∈ rows, word r.2 ≠ 0) at h
    exact ⟨fun eq => by contradiction, fun success => (h success.1).elim⟩
  | some out =>
    obtain ⟨yes,no⟩ := out
    rw [result] at h
    obtain ⟨pos,y,n,a,b⟩ := h
    rw [comparator yes no (y.trans n.symm)]
    simp only [init,zeros,Nat.zero_add] at a b
    rw [a,b,separate_stake]
    exact ⟨fun strict => ⟨pos,strict⟩,And.right⟩

section BinaryField
variable {F : Type} [Field F] [CharP F 2]

def bit (b : Bool) : F := if b then 1 else 0

private theorem twice : (1 : F) + 1 = 0 := by
  have h := (CharP.cast_eq_zero_iff F 2 2).mpr (dvd_refl 2)
  calc
    (1 : F) + 1 = (2 : Nat) := by norm_num
    _ = 0 := h

omit [CharP F 2] in theorem bit_iff (x : F) : x*x = x ↔ ∃ b, x = bit b := by
  constructor
  · intro h
    have factor : x * (x - 1) = 0 := by rw [mul_sub,mul_one,h,sub_self]
    rcases mul_eq_zero.mp factor with h | h
    · exact ⟨false,h⟩
    · exact ⟨true,sub_eq_zero.mp h⟩
  · rintro ⟨b,rfl⟩
    cases b <;> simp [bit]

theorem xor_bit (x y : Bool) : bit (F := F) (x ^^ y) = bit x + bit y := by
  cases x <;> cases y <;> simp [bit,twice (F := F)]

omit [CharP F 2] in theorem and_bit (x y : Bool) : bit (F := F) (x && y) = bit x * bit y := by
  cases x <;> cases y <;> simp [bit]

theorem not_bit (x : Bool) : bit (F := F) (!x) = 1 + bit x := by
  cases x <;> simp [bit,twice (F := F)]

/-- The assignments in roster::add and roster::quorum are the Boolean
    adder and subtractor, given the field bit constraints. -/
theorem step_gates (x y c : Bool) :
    bit (F := F) (sumBit x y c) = bit x + bit y + bit c ∧
    bit (F := F) (carryBit x y c) =
      bit c + (bit x + bit c) * (bit y + bit c) ∧
    bit (F := F) (borrowBit x y c) =
      bit c + (1 + bit x + bit c) * (bit y + bit c) := by
  simp only [sumBit,carryBit,borrowBit,xor_bit,and_bit,not_bit,and_self]

end BinaryField
end Compact.Full.Quorum
