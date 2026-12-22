module

public import Clean.Circomlib.Comparators
public import Clean.Circuit
public import Clean.Gadgets.Boolean
public import Clean.Utils.Tactics.ProvableStructDeriving

@[expose] public section

open Clean
namespace FatPointer

/-- An active seat. A false validation bit matters only for a selected seat. -/
def seatWeight (stake : ℕ) (selected valid : Bool) : Option ℕ :=
  if stake = 0 ∨ (selected = true ∧ valid = false) then none
  else some (if selected then stake else 0)

def quorum (signed total : ℕ) : Bool := decide (signed ≤ total ∧ 2 * total < 3 * signed)

def siblings (left right width : ℕ) : Bool :=
  decide (0 < width ∧ width ≤ 512 ∧ width &&& (width - 1) = 0 ∧
          left % (2 * width) = 0 ∧ right = left + width ∧ right + width ≤ 1024)

/-- For every accepted merge, a roster seat can only come from one child.
    The union covers the full parent interval, without gaps. -/
theorem partition {left right width : ℕ} (h : siblings left right width) (i : ℕ) :
    ((left ≤ i ∧ i < left + 2 * width) ↔
      (left ≤ i ∧ i < left + width) ∨ (right ≤ i ∧ i < right + width)) ∧
    ¬ ((left ≤ i ∧ i < left + width) ∧ (right ≤ i ∧ i < right + width)) := by
  simp only [siblings, decide_eq_true_eq] at h
  omega

def maxStake : ℕ := 2 ^ 32 - 1

/-- Bounds sufficient both for the machine arithmetic and for field comparisons. -/
theorem products_fit {signed total : ℕ}
    (hs : signed ≤ total) (ht : total ≤ 1024 * maxStake) :
    2 * total < 2 ^ 44 ∧ 3 * signed < 2 ^ 44 ∧ 2 ^ 44 < (2 ^ 64 : ℕ) := by
  unfold maxStake at ht
  omega

theorem quorum_iff {signed total : ℕ} :
    quorum signed total ↔ signed ≤ total ∧ 2 * total / 3 + 1 ≤ signed := by
  simp only [quorum, decide_eq_true_eq]
  omega

variable {p : ℕ} [Fact p.Prime]
structure Seat (F : Type) where
  stake : F
  selected : F
  valid : F
  weight : F
deriving ProvableStruct

def seat : FormalAssertion (F p) Seat where
  main s := do
    assertBool s.selected
    assertBool s.valid
    let inv ← witness (s.stake⁻¹)
    s.stake * inv === 1
    s.selected * (1 - s.valid) === 0
    s.weight === s.selected * s.stake
  Spec s := IsBool s.selected ∧ IsBool s.valid ∧ s.stake ≠ 0 ∧
    (s.selected = 1 → s.valid = 1) ∧
    s.weight = if s.selected = 1 then s.stake else 0
  soundness := by
    circuit_proof_start
    obtain ⟨s, v, inv, gate, weight⟩ := h_holds
    refine ⟨s, v, ?_, ?_, ?_⟩
    · intro h
      simp [h] at inv
    · intro h
      simp [h, sub_eq_zero] at gate
      exact gate.symm
    · rcases s with h | h <;> simp [h, weight]
  completeness := by
    circuit_proof_start
    obtain ⟨s, v, nz, valid, weight⟩ := h_spec
    refine ⟨s, v, ?_, ?_, ?_⟩
    · rw [h_env, mul_inv_cancel₀ nz]
    · rcases s with h | h
      · simp [h]
      · simp [h, valid h]
    · rcases s with h | h <;> simp [h, weight]

/-- The executable predicate tested against Rust and the Clean relation agree on
    boolean encodings. The input and output weights must fit in the field. -/
theorem seat_iff (stake weight : ℕ) (s v : Bool) (hs : stake < p) (hw : weight < p) :
    (seat (p := p)).Spec ⟨stake, if s then 1 else 0, if v then 1 else 0, weight⟩ ↔
    seatWeight stake s v = some weight := by
  have eq (a b : ℕ) (ha : a < p) (hb : b < p) :
      ((a : F p) = b) ↔ a = b := by
    refine ⟨fun h => ?_, fun h => by rw [h]⟩
    simpa [ZMod.val_natCast_of_lt ha, ZMod.val_natCast_of_lt hb] using congrArg ZMod.val h
  have z : 0 < p := (Fact.out : Nat.Prime p).pos
  have sz := eq stake 0 hs z
  have wz := eq weight 0 hw z
  simp only [Nat.cast_zero] at sz wz
  cases s <;> cases v <;>
    simp [seat, IsBool, sz, wz, eq weight stake hw hs, seatWeight] <;> grind

/-- The child ranges and totals enter from authenticated journals. -/
structure Merge (F : Type) where
  s₁ : F
  t₁ : F
  s₂ : F
  t₂ : F
  signed : F
  total : F
deriving ProvableStruct

/-- Every merge preserves the bounds required by its parent. -/
theorem merge_bounds {s₁ t₁ s₂ t₂ w : ℕ} (hw : w ≤ 512)
    (a : s₁ ≤ t₁ ∧ t₁ ≤ w * maxStake) (b : s₂ ≤ t₂ ∧ t₂ ≤ w * maxStake) :
    s₁ + s₂ ≤ t₁ + t₂ ∧ t₁ + t₂ ≤ 2 * w * maxStake ∧ t₁ + t₂ < 2 ^ 42 := by
  unfold maxStake at *
  omega

/-- Checked independently of the shape predicate. For a valid pair of siblings
    the caller supplies a common width and two bounded child totals. -/
def mergeCircuit (hp : 2 ^ 45 < p) (w : ℕ) (hw : w ≤ 512) :
    FormalAssertion (F p) Merge where
  main m := do
    m.signed === m.s₁ + m.s₂
    m.total === m.t₁ + m.t₂
  Assumptions m :=
    (m.s₁.val ≤ m.t₁.val ∧ m.t₁.val ≤ w * maxStake) ∧
    (m.s₂.val ≤ m.t₂.val ∧ m.t₂.val ≤ w * maxStake)
  Spec m := m.signed.val = m.s₁.val + m.s₂.val ∧ m.total.val = m.t₁.val + m.t₂.val ∧
    m.signed.val ≤ m.total.val ∧ m.total.val ≤ 2 * w * maxStake
  soundness := by
    circuit_proof_start
    obtain ⟨hs, ht, bound⟩ := merge_bounds hw h_assumptions.1 h_assumptions.2
    rw [h_holds.1, h_holds.2, ZMod.val_add_of_lt (by omega), ZMod.val_add_of_lt (by omega)]
    exact ⟨rfl, rfl, hs, ht⟩
  completeness := by
    circuit_proof_start
    obtain ⟨hs, _, bound⟩ := merge_bounds hw h_assumptions.1 h_assumptions.2
    constructor
    · apply ZMod.val_injective p
      rw [ZMod.val_add_of_lt (by omega), h_spec.1]
    · apply ZMod.val_injective p
      rw [ZMod.val_add_of_lt (by omega), h_spec.2.1]

/-- No modular reduction occurs in either argument of the 44-bit comparator. -/
private theorem scaled (hp : 2 ^ 45 < p) (s t : F p)
    (h : s.val ≤ t.val ∧ t.val ≤ 1024 * maxStake) :
    (t + t).val = 2 * t.val ∧ (s + s + s).val = 3 * s.val ∧
    (t + t).val < 2 ^ 44 ∧ (s + s + s).val ≤ 2 ^ 44 := by
  obtain ⟨ht, hs, _⟩ := products_fit h.1 h.2
  have ht' : t.val + t.val < p := by omega
  have hs' : s.val + s.val < p := by omega
  have hs'' : (s + s).val + s.val < p := by
    rw [ZMod.val_add_of_lt hs']
    omega
  rw [ZMod.val_add_of_lt ht', ZMod.val_add_of_lt hs'', ZMod.val_add_of_lt hs']
  omega

variable [Fact (p > 2)]

def quorumCircuit (hp : 2 ^ 45 < p) : FormalCircuit (F p) fieldPair field where
  main := fun (s, t) => Circomlib.LessThan.circuit 44 hp (t + t, s + s + s)
  Assumptions := fun (s, t) => s.val ≤ t.val ∧ t.val ≤ 1024 * maxStake
  Spec := fun (s, t) out => out = if quorum s.val t.val then 1 else 0
  soundness := by
    circuit_proof_start [Circomlib.LessThan.circuit]
    subst input
    obtain ⟨h₂, h₃, bounds⟩ := scaled hp _ _ h_assumptions
    simpa only [h₂, h₃, quorum, decide_eq_true_eq, h_assumptions.1, true_and] using h_holds bounds
  completeness := by
    circuit_proof_start [Circomlib.LessThan.circuit]
    subst input
    exact (scaled hp _ _ h_assumptions).2.2

end FatPointer
