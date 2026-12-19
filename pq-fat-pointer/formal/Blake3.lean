module

public import FatPointer

@[expose] public section

open Clean
namespace FatPointer.Blake3

/-- The packed circuit has bit columns for the inputs and all carry-outs.
    Addition in the binary field is XOR. Only the carry needs a product. -/
structure Adder (K : Type) where
  x : K
  y : K
  cin : K
  cout : K
deriving ProvableStruct

def output (x y cin : F 2) : F 2 := x + cin + y

def exact (x y cin cout : F 2) : Prop :=
  x.val + y.val + cin.val = (output x y cin).val + 2 * cout.val

theorem gate_iff (x y cin cout : F 2) :
    ((x + cin) * (y + cin) = cin + cout) ↔ exact x y cin cout := by
  have bit (v : F 2) : v = 0 ∨ v = 1 := by
    have hv := v.val_lt
    have cases : v.val = 0 ∨ v.val = 1 := by omega
    rcases cases with h | h
    · left
      exact ZMod.val_injective 2 h
    · right
      exact ZMod.val_injective 2 h
  rcases bit x with rfl | rfl <;> rcases bit y with rfl | rfl <;>
    rcases bit cin with rfl | rfl <;> rcases bit cout with rfl | rfl <;>
    unfold exact output <;> decide

def adder : FormalAssertion (F 2) Adder where
  main a := do
    (a.x + a.cin) * (a.y + a.cin) === a.cin + a.cout
  Spec a := exact a.x a.y a.cin a.cout
  soundness := by
    circuit_proof_start
    exact (gate_iff ..).mp h_holds
  completeness := by
    circuit_proof_start
    exact (gate_iff ..).mpr h_spec

/-- Connect each carry to the next more significant bit. The indices track
    the two operands, carry-in, result, and final carry-out respectively. -/
inductive Ripple : ℕ → ℕ → ℕ → ℕ → ℕ → ℕ → Prop
  | nil (c : F 2) : Ripple 0 0 0 c.val 0 c.val
  | cons {n a b s c : ℕ} {x y cin cout : F 2}
      (gate : adder.Spec ⟨x, y, cin, cout⟩)
      (rest : Ripple n a b cout.val s c) :
      Ripple (n+1) (x.val + 2*a) (y.val + 2*b) cin.val ((output x y cin).val + 2*s) c

theorem Ripple.correct {n a b i s c : ℕ} (r : Ripple n a b i s c) :
    a + b + i = s + 2^n * c ∧ s < 2^n := by
  induction r with
  | nil => simp
  | @cons n a b s c x y cin cout gate _ ih =>
    change exact x y cin cout at gate
    unfold exact at gate
    have bound := (output x y cin).val_lt
    rw [pow_succ, Nat.mul_right_comm (2^n) 2 c]
    omega

theorem add32 {a b s c : ℕ} (r : Ripple 32 a b 0 s c) :
    (a + b) % 2^32 = s := by
  obtain ⟨h, hs⟩ := r.correct
  omega

/-- The parallel witness generator computes one word containing the
    carry out of each bit position, including the high bit. -/
def carryWord (x y : BitVec 32) : BitVec 32 :=
  (x &&& y) ||| ((x ^^^ y) &&& ~~~(x + y))

theorem carry_bits (x y : BitVec 32) (i : Fin 32) :
    (carryWord x y).getLsbD i = BitVec.carry (i.val + 1) x y false := by
  simp only [carryWord, BitVec.getLsbD_or, BitVec.getLsbD_and, BitVec.getLsbD_xor,
    BitVec.getLsbD_not, BitVec.getLsbD_add i.isLt, i.isLt, decide_true,
    Bool.true_and, BitVec.carry_succ]
  cases x.getLsbD i <;> cases y.getLsbD i <;> cases BitVec.carry i x y false <;> decide

def fieldBit (b : Bool) : F 2 := if b then 1 else 0

/-- Each generated carry satisfies the Clean adder specification, and
    the adder's output equals the bit in the wrapping sum. -/
theorem trace_adder (x y : BitVec 32) (i : Fin 32) :
    let a := fieldBit (x.getLsbD i)
    let b := fieldBit (y.getLsbD i)
    let c := fieldBit (BitVec.carry i x y false)
    adder.Spec ⟨a, b, c, fieldBit ((carryWord x y).getLsbD i)⟩ ∧
      output a b c = fieldBit ((x + y).getLsbD i) := by
  dsimp only
  rw [carry_bits, BitVec.carry_succ, BitVec.getLsbD_add i.isLt]
  simp only [adder, exact]
  cases x.getLsbD i <;> cases y.getLsbD i <;> cases BitVec.carry i x y false <;> decide

/-- Adjacent words are packed with the earlier word in the low half. -/
theorem pack_pair (lo hi : BitVec 32) (i : Fin 32) :
    let w := lo.setWidth 64 ||| (hi.setWidth 64 <<< 32)
    w.getLsbD i = lo.getLsbD i ∧ w.getLsbD (32 + i.val) = hi.getLsbD i := by
  dsimp only
  have h := i.isLt
  simp [h, show i.val < 64 by omega,
    show ¬32 + i.val < 32 by omega, show 32 + i.val < 64 by omega]

end FatPointer.Blake3
