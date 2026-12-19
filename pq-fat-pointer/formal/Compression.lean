module

public import Blake3

@[expose] public section

namespace FatPointer.Blake3

abbrev Word := BitVec 32
abbrev Digest := Vector Word 8

/-- A witness word supplies one carry-out per bit. Shifting it left
    wires bit i to the next carry-in and sets the first carry-in to zero. -/
def Gates (x y c : Word) : Prop :=
  ∀ i : Fin 32, adder.Spec ⟨fieldBit (x.getLsbD i), fieldBit (y.getLsbD i),
    fieldBit ((c <<< 1).getLsbD i), fieldBit (c.getLsbD i)⟩

theorem incoming (x y : Word) (i : ℕ) (hi : i < 32) :
    (carryWord x y <<< 1).getLsbD i = BitVec.carry i x y false := by
  cases i with
  | zero => simp
  | succ j =>
    have h := carry_bits x y ⟨j, by omega⟩
    simpa [hi, show j < 32 by omega] using h

theorem sum_word (x y : Word) :
    (x ^^^ (carryWord x y <<< 1) ^^^ y) = x + y := by
  apply BitVec.eq_of_getLsbD_eq
  intro i hi
  rw [BitVec.getLsbD_xor, BitVec.getLsbD_xor, incoming x y i hi, BitVec.getLsbD_add hi]
  cases x.getLsbD i <;> cases y.getLsbD i <;> cases BitVec.carry i x y false <;> decide

theorem gates_ok (x y : Word) : Gates x y (carryWord x y) := by
  intro i
  rw [incoming x y i i.isLt]
  exact (trace_adder x y i).1

theorem gates_iff (x y c : Word) : Gates x y c ↔ c = carryWord x y := by
  have unique (a b d z z' : Bool) :
      adder.Spec ⟨fieldBit a, fieldBit b, fieldBit d, fieldBit z⟩ →
      adder.Spec ⟨fieldBit a, fieldBit b, fieldBit d, fieldBit z'⟩ → z = z' := by
    simp only [adder, exact]
    cases a <;> cases b <;> cases d <;> cases z <;> cases z' <;> decide
  refine ⟨fun h => ?_, fun h => h.symm ▸ gates_ok x y⟩
  apply BitVec.eq_of_getLsbD_eq
  intro i hi
  induction i with
  | zero =>
    have h₀ := h ⟨0, hi⟩
    have h₁ := gates_ok x y ⟨0, hi⟩
    simp only [BitVec.getLsbD_shiftLeft] at h₀ h₁
    exact unique _ _ _ _ _ h₀ h₁
  | succ i ih =>
    have h₀ := h ⟨i + 1, hi⟩
    have h₁ := gates_ok x y ⟨i + 1, hi⟩
    simp only [BitVec.getLsbD_shiftLeft, Nat.add_sub_cancel,
      ih (by omega)] at h₀ h₁
    exact unique _ _ _ _ _ h₀ h₁

/-- In a schedule with n additions, each continuation receives the
    sum reconstructed from that addition. All other operations are
    deterministic and consume no carry words. -/
inductive Program : ℕ → Type
  | done (out : Digest) : Program 0
  | add {n : ℕ} (x y : Word) (next : Word → Program n) : Program (n + 1)

namespace Program

def eval : {n : ℕ} → Program n → Digest
  | _, .done out => out
  | _, .add x y next => (next (x + y)).eval

def witness : {n : ℕ} → Program n → List Word
  | _, .done _ => []
  | _, .add x y next => carryWord x y :: (next (x + y)).witness

def check : {n : ℕ} → Program n → List Word → Digest → Prop
  | _, .done out, cs, claimed => cs = [] ∧ claimed = out
  | _, .add .., [], _ => False
  | _, .add x y next, c :: cs, claimed =>
      Gates x y c ∧ (next (x ^^^ (c <<< 1) ^^^ y)).check cs claimed

theorem witness_length {n : ℕ} (p : Program n) : p.witness.length = n := by
  induction p with
  | done => rfl
  | add _ _ _ ih => simp only [witness, List.length_cons, ih]

theorem check_iff {n : ℕ} (p : Program n) (cs : List Word) (o : Digest) :
    p.check cs o ↔ cs = p.witness ∧ o = p.eval := by
  induction p generalizing cs with
  | done => rfl
  | add x y next ih =>
    cases cs with
    | nil => simp [check, witness]
    | cons c cs =>
      simp only [check, gates_iff, eval, witness, List.cons.injEq]
      by_cases h : c = carryWord x y
      · subst c
        rw [sum_word, ih, and_assoc]
      · simp [h]

end Program

/-- One bit plane per linear form, packed into 32-bit words. Each
    bit position is a separate x * y = z constraint over F₂. -/
structure Wire where
  x : Word
  y : Word
  z : Word

def Wire.holds (w : Wire) : Prop := w.x &&& w.y = w.z

def addWire (x y c : Word) : Wire :=
  let cin := c <<< 1
  ⟨x ^^^ cin, y ^^^ cin, cin ^^^ c⟩

theorem addWire_iff (x y c : Word) : (addWire x y c).holds ↔ Gates x y c := by
  have bit (a b cin cout : Bool) :
      ((a ^^ cin) && (b ^^ cin)) = (cin ^^ cout) ↔
      adder.Spec ⟨fieldBit a, fieldBit b, fieldBit cin, fieldBit cout⟩ := by
    simp only [adder, exact]
    cases a <;> cases b <;> cases cin <;> cases cout <;> decide
  unfold Wire.holds addWire
  dsimp only
  constructor
  · intro h i
    apply (bit ..).mp
    have e := congrArg (fun w : Word => w.getLsbD i) h
    simpa only [BitVec.getLsbD_and, BitVec.getLsbD_xor] using e
  · intro h
    apply BitVec.eq_of_getLsbD_eq
    intro i hi
    simp only [BitVec.getLsbD_and, BitVec.getLsbD_xor]
    exact (bit ..).mpr (h ⟨i, hi⟩)

def outputWires (o claimed : Digest) : List Wire :=
  (List.finRange 8).map fun i => ⟨0, 0, o.get i ^^^ claimed.get i⟩

theorem outputWires_iff (o claimed : Digest) :
    (∀ w ∈ outputWires o claimed, w.holds) ↔ claimed = o := by
  simp only [outputWires, List.forall_mem_map, List.mem_finRange, true_implies,
    Wire.holds]
  constructor
  · intro h
    apply Vector.ext
    intro i hi
    exact (BitVec.xor_eq_zero_iff.mp (h ⟨i, hi⟩).symm).symm
  · rintro rfl i
    simp

/-- Expand the packed linear forms even for a false claim or an
    incorrect tape. A separate length check excludes missing or extra words. -/
def Program.wires : {n : ℕ} → Program n → List Word → Digest → List Wire
  | _, .done out, _, claimed => outputWires out claimed
  | _, .add .., [], _ => []
  | _, .add x y next, c :: cs, claimed =>
      addWire x y c :: (next (x ^^^ (c <<< 1) ^^^ y)).wires cs claimed

theorem Program.wires_iff {n : ℕ} (p : Program n) (cs : List Word) (o : Digest) :
    (cs.length = n ∧ ∀ w ∈ p.wires cs o, w.holds) ↔ p.check cs o := by
  induction p generalizing cs with
  | done => simp only [wires, outputWires_iff, List.length_eq_zero_iff, check]
  | add x y next ih =>
    cases cs with
    | nil => simp [check]
    | cons c cs =>
      simp only [wires, List.length_cons, Nat.succ.injEq, List.forall_mem_cons,
        addWire_iff, check]
      rw [and_left_comm, ih]

theorem Program.wires_length {n : ℕ} (p : Program n) (cs : List Word) (o : Digest)
    (h : cs.length = n) : (p.wires cs o).length = n + 8 := by
  induction p generalizing cs with
  | done => simp [wires, outputWires]
  | add x y next ih =>
    cases cs with
    | nil => simp at h
    | cons c cs =>
      simp only [List.length_cons, Nat.succ.injEq] at h
      rw [wires, List.length_cons, ih _ cs h]

abbrev State := Vector Word 16

structure Block where
  key : Vector Word 8
  message : Vector Word 16
  control : Vector Word 4

def initial (input : Block) : State :=
  let iv : Vector Word 4 := #v[0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a]
  input.key ++ iv ++ input.control

def digest (s : State) : Digest :=
  Vector.ofFn fun i : Fin 8 => s[i.val] ^^^ s[i.val + 8]

/-- The two halves of G have the same dataflow with different rotations. -/
structure Half where
  a : Fin 16
  b : Fin 16
  c : Fin 16
  d : Fin 16
  m : Word
  rd : ℕ
  rb : ℕ

def g (a b c d : Fin 16) (x y : Word) : List Half :=
  [⟨a, b, c, d, x, 16, 12⟩, ⟨a, b, c, d, y, 8, 7⟩]

def roundPlan (m : Vector Word 16) : List Half :=
  g 0 4 8 12 m[0] m[1] ++ g 1 5 9 13 m[2] m[3] ++
  g 2 6 10 14 m[4] m[5] ++ g 3 7 11 15 m[6] m[7] ++
  g 0 5 10 15 m[8] m[9] ++ g 1 6 11 12 m[10] m[11] ++
  g 2 7 8 13 m[12] m[13] ++ g 3 4 9 14 m[14] m[15]

/-- The Rust loop computes b, c, d from the column and pass number.
    Its order matters because every addition consumes a witness word. -/
def loopPlan (m : Vector Word 16) : List Half :=
  (List.finRange 2).flatMap fun pass =>
    (List.finRange 4).flatMap fun col =>
      let a := col.val
      let p := pass.val
      let i := 8 * p + 2 * a
      g ⟨a, by omega⟩ ⟨4 + (a + p) % 4, by omega⟩
        ⟨8 + (a + 2*p) % 4, by omega⟩ ⟨12 + (a + 3*p) % 4, by omega⟩
        m[i] m[i+1]

theorem loopPlan_eq (m : Vector Word 16) : loopPlan m = roundPlan m := by
  rfl

/-- The linear evaluator's masked source index implements the rotation
    used by the word evaluator, including positions that wrap around. -/
theorem rotate_xor_bit (x y : Word) (r : ℕ) (i : Fin 32) :
    let j := (i.val + r) &&& 31
    ((x ^^^ y).rotateRight r).getLsbD i = (x.getLsbD j ^^ y.getLsbD j) := by
  dsimp only
  have index : (i.val + r) &&& 31 = (i.val + r) % 32 :=
    Nat.and_two_pow_sub_one_eq_mod _ 5
  rw [index, BitVec.getLsbD_rotateRight, ← BitVec.getLsbD_xor]
  split
  · congr 1
    omega
  · rw [decide_eq_true i.isLt, Bool.true_and]
    congr 1
    omega

def permutation : Vector (Fin 16) 16 := #v[2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8]

def rounds : ℕ → Vector Word 16 → List Half
  | 0, _ => []
  | n + 1, m => roundPlan m ++ rounds n (permutation.map m.get)

theorem rounds_length (n : ℕ) (m : Vector Word 16) :
    (rounds n m).length = 16 * n := by
  induction n generalizing m with
  | zero => rfl
  | succ n ih =>
    rw [rounds, List.length_append, ih, show (roundPlan m).length = 16 by rfl]
    omega

def mixD (s : State) (op : Half) (a : Word) : Word :=
  (s.get op.d ^^^ a).rotateRight op.rd

def update (s : State) (op : Half) (a c : Word) : State :=
  let b := (s.get op.b ^^^ c).rotateRight op.rb
  let d := mixD s op a
  (((s.set op.a a).set op.b b).set op.c c).set op.d d

/-- Word-level specification using ordinary wrapping additions. -/
def step (s : State) (op : Half) : State :=
  let a := s.get op.a + s.get op.b + op.m
  let c := s.get op.c + mixD s op a
  update s op a c

def compress (input : Block) : Digest :=
  digest ((rounds 7 input.message).foldl step (initial input))

/-- In the constrained evaluation, the two additions computing a
    precede the one computing c in every half of G. -/
def schedule : (ops : List Half) → State → Program (3 * ops.length)
  | [], s => .done (digest s)
  | op :: ops, s =>
    .add (s.get op.a) (s.get op.b) fun ab =>
    .add ab op.m fun a =>
    .add (s.get op.c) (mixD s op a) fun c =>
    schedule ops (update s op a c)

theorem eval_schedule (ops : List Half) (s : State) :
    (schedule ops s).eval = digest (ops.foldl step s) := by
  induction ops generalizing s with
  | nil => rfl
  | cons op ops ih => exact ih (step s op)

def carries (input : Block) : List Word :=
  (schedule (rounds 7 input.message) (initial input)).witness

def valid (input : Block) (cs : List Word) (out : Digest) : Prop :=
  (schedule (rounds 7 input.message) (initial input)).check cs out

theorem carries_length (input : Block) : (carries input).length = 336 := by
  rw [carries, Program.witness_length, rounds_length]

/-- For a fixed padded input, the 336 carry words and eight claimed
    outputs satisfying the modeled compression constraints are unique. -/
theorem valid_iff (input : Block) (cs : List Word) (out : Digest) :
    valid input cs out ↔ cs = carries input ∧ out = compress input := by
  rw [valid, Program.check_iff, eval_schedule]
  rfl

def wires (input : Block) (cs : List Word) (out : Digest) : List Wire :=
  (schedule (rounds 7 input.message) (initial input)).wires cs out

theorem gate_count (input : Block) (cs : List Word) (out : Digest)
    (h : cs.length = 336) : (wires input cs out).length * 32 = 11008 := by
  rw [wires, Program.wires_length, rounds_length]
  rw [rounds_length]
  exact h

theorem wires_iff (input : Block) (cs : List Word) (out : Digest) :
    (cs.length = 336 ∧ ∀ w ∈ wires input cs out, w.holds) ↔
    cs = carries input ∧ out = compress input := by
  rw [← valid_iff, valid, ← Program.wires_iff]
  exact and_congr (by rw [rounds_length]) Iff.rfl

end FatPointer.Blake3
