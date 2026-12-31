module
public import FullTensor
public import Mathlib.Algebra.BigOperators.Fin

/-!
Witness-only top level packing in `engine/src/flat/full/arith.rs`.
An entry is an auxiliary address and the *word encoding* of a base-field
coefficient. The encoding 2^j is not a natural-number cast into the field.
The reverse pass reuses the destinations and sends of `FullTensor`.
-/

@[expose] public section
namespace Compact.PackOp
open Compact.Tensor

structure Wire where
  owner : ℕ
  id : UInt32

def index (w : Wire) : ℕ := (w.id &&& 0x1fffffff).toNat

variable {n owner first : ℕ} {ws : Fin n → Wire} {witness : Bool}

/-- The mask checks both kind bits and excludes WIDE. The owner token
models builder identity. No operand value participates in this guard. -/
structure Eligible (witness : Bool) (owner first : ℕ) (ws : Fin n → Wire) : Prop where
  mode : witness = true
  lower : 2 ≤ n
  upper : n ≤ 64
  narrow : ∀ j, (ws j).id &&& 0xe0000000 = 0x40000000
  consecutive : ∀ j, index (ws j) = first + j.val
  same : ∀ j, (ws j).owner = owner

/-- Public conditions tested by the witness fast path. For lengths above
64 the caller rejects before choosing a path. -/
def accepts (witness : Bool) (owner first : ℕ) (ws : Fin n → Wire) : Bool :=
  witness && decide (2 ≤ n) && decide (n ≤ 64) &&
    (List.finRange n).all fun j =>
      decide ((ws j).id &&& 0xe0000000 = 0x40000000) &&
      decide (index (ws j) = first + j.val) && decide ((ws j).owner = owner)

theorem accepts_iff : accepts witness owner first ws = true ↔ Eligible witness owner first ws := by
  simp only [accepts, Bool.and_eq_true, decide_eq_true_eq, List.all_eq_true, List.mem_finRange,
    forall_true_left]
  constructor
  · rintro ⟨⟨⟨m, l⟩, u⟩, a⟩
    exact ⟨m, l, u, fun j => (a j).1.1, fun j => (a j).1.2, fun j => (a j).2⟩
  · intro h
    exact ⟨⟨⟨h.mode, h.lower⟩, h.upper⟩, fun j => ⟨⟨h.narrow j, h.consecutive j⟩, h.same j⟩⟩

/-- The raw identifier reconstructed by the compact transpose is the
original AUX identifier, including every high kind/width bit. -/
theorem reconstructed (h : Eligible witness owner first ws) (j : Fin n) :
    (ws j).id.toNat = 0x40000000 ||| (first + j.val) := by
  have join (x : UInt32) :
      x.toNat = (x &&& 0xe0000000).toNat ||| (x &&& 0x1fffffff).toNat := by
    rw [UInt32.toNat_and, UInt32.toNat_and, ← Nat.and_or_distrib_left,
      show (0xe0000000 : UInt32).toNat ||| (0x1fffffff : UInt32).toNat = 2 ^ 32 - 1 from rfl,
      Nat.and_two_pow_sub_one_eq_mod, Nat.mod_eq_of_lt x.toNat_lt]
  rw [join (ws j).id, h.narrow, ← h.consecutive]
  rfl

theorem index_bound (x : Wire) : index x < 2 ^ 29 := by
  unfold index
  rw [UInt32.toNat_and]
  exact Nat.and_lt_two_pow _ (by decide)

theorem addresses (h : Eligible witness owner first ws) :
    index (ws ⟨0, by have := h.lower; omega⟩) = first ∧
    first + n ≤ 2 ^ 29 ∧
    (UInt32.ofNat first).toNat = first ∧ (UInt8.ofNat n).toNat = n ∧
    Function.Injective (fun j => index (ws j)) := by
  have lo := h.lower
  have hi := h.upper
  have bound := index_bound (ws ⟨n - 1, by omega⟩)
  rw [h.consecutive] at bound
  dsimp at bound
  refine ⟨by rw [h.consecutive]; rfl, by omega, ?_, ?_, ?_⟩
  · rw [UInt32.toNat_ofNat', Nat.mod_eq_of_lt (by omega)]
  · rw [UInt8.toNat_ofNat', Nat.mod_eq_of_lt (by omega)]
  · intro i j eq
    change index (ws i) = index (ws j) at eq
    rw [h.consecutive, h.consecutive] at eq
    exact Fin.ext (Nat.add_left_cancel eq)

def shift (j : ℕ) := ((1 : UInt64) <<< UInt64.ofNat j).toNat

theorem shift_exact {j : ℕ} (hj : j < 64) : shift j = 2 ^ j := by
  have bound : 2 ^ j < 2 ^ 64 := Nat.pow_lt_pow_right (by decide) hj
  unfold shift
  rw [UInt64.toNat_shiftLeft, UInt64.toNat_ofNat', Nat.mod_eq_of_lt (by omega : j < 2 ^ 64),
    Nat.mod_eq_of_lt hj, Nat.shiftLeft_eq, show (1 : UInt64).toNat = 1 from rfl,
    one_mul, Nat.mod_eq_of_lt bound]

abbrev Entry := ℕ × ℕ

/-- Original scale/add expansion, enumerating the supplied wires. -/
def expanded (ws : Fin n → Wire) : List Entry :=
  List.ofFn fun j => (index (ws j), 2 ^ j.val)

/-- The descriptor loop reconstructs addresses from its first index. -/
def packed (first n : ℕ) : List Entry :=
  List.ofFn fun j : Fin n => (first + j.val, shift j.val)

/-- List equality fixes all positions and coefficients, including j = 63. -/
theorem ordered (h : Eligible witness owner first ws) :
    packed first n = expanded ws := by
  unfold packed expanded
  congr 1
  funext j
  rw [h.consecutive, shift_exact (j.val_lt_of_le h.upper)]

variable {F B : Type} [CommSemiring F] [CommSemiring B]

/-- Base multiplication and extension multiplication have a common
interpretation through the base-field embedding. Inputs can be arbitrary. -/
def eval (decode values : ℕ → F) (terms : List Entry) : F :=
  terms.foldl (fun v e => v + values e.1 * decode e.2) 0

theorem columns (h : Eligible witness owner first ws) (decode values : ℕ → F) :
    eval decode values (packed first n) = eval decode values (expanded ws) := by
  rw [ordered h]

theorem assignment (h : Eligible witness owner first ws) (embed : B →+* F)
    (decode values : ℕ → B) :
    embed (eval decode values (packed first n)) =
      eval (embed ∘ decode) (embed ∘ values) (expanded ws) := by
  rw [ordered h]
  unfold eval
  have lift (xs : List Entry) (v : B) :
      embed (xs.foldl (fun a e => a + values e.1 * decode e.2) v) =
        xs.foldl (fun a e => a + embed (values e.1) * embed (decode e.2)) (embed v) := by
    induction xs generalizing v with
    | nil => rfl
    | cons e xs ih => rw [List.foldl_cons, List.foldl_cons, ih, map_add, map_mul]
  rw [lift, map_zero]
  rfl

/-- Reverse traversal of the expanded additions sends w to the partial
sum and w times the corresponding scale to the current auxiliary. -/
def step (ctx : Context F) (decode : ℕ → F) (w : F) (dst : Acc F) (e : Entry) :=
  send ctx dst (.aux e.1) (w * decode e.2)

def reversePass (ctx : Context F) (decode : ℕ → F) (w : F)
    (dst : Acc F) (xs : List Entry) : Acc F :=
  xs.foldr (fun e a => step ctx decode w a e) dst

def packPass (ctx : Context F) (decode : ℕ → F) (w : F)
    (dst : Acc F) (xs : List Entry) : Acc F :=
  xs.foldl (step ctx decode w) dst

private theorem move (ctx : Context F) (decode : ℕ → F) (w : F)
    (dst : Acc F) (e : Entry) (xs : List Entry) :
    packPass ctx decode w (step ctx decode w dst e) xs =
      step ctx decode w (packPass ctx decode w dst xs) e := by
  induction xs generalizing dst with
  | nil => rfl
  | cons a xs ih =>
    have swap : step ctx decode w (step ctx decode w dst e) a =
        step ctx decode w (step ctx decode w dst a) e := by
      funext t
      exact add_right_comm _ _ _
    change packPass _ _ _ (step _ _ _ (step _ _ _ _ _) _) xs =
      step _ _ _ (packPass _ _ _ (step _ _ _ _ _) xs) _
    rw [swap, ih]

/-- Forward iteration over the pack produces exactly the reverse-order
scale/add contributions for every target, any starting state and weight. -/
theorem transpose (h : Eligible witness owner first ws) (ctx : Context F)
    (decode : ℕ → F) (w : F) (dst : Acc F) :
    packPass ctx decode w dst (packed first n) =
      reversePass ctx decode w dst (expanded ws) := by
  rw [ordered h]
  generalize expanded ws = xs
  induction xs with
  | nil => rfl
  | cons e xs ih =>
    change packPass ctx decode w (step ctx decode w dst e) xs =
      step ctx decode w (reversePass ctx decode w dst xs) e
    rw [move, ih]

/-- Each destination receives its coefficient in the original affine
form times w. The offset, existing weights and all other targets remain. -/
theorem affine (ctx : Context F) (decode : ℕ → F) (w : F) (dst : Acc F)
    (xs : List Entry) (t : Target) :
    packPass ctx decode w dst xs t =
      dst t + w * eval decode (fun i => coefficient ctx t (.aux i)) xs := by
  have aux (ys : List Entry) (d : Acc F) (v : F) :
      packPass ctx decode w d ys t + w * v =
      d t + w * ys.foldl (fun z e => z + coefficient ctx t (.aux e.1) * decode e.2) v := by
    induction ys generalizing d v with
    | nil => rfl
    | cons e ys ih =>
      change packPass ctx decode w (step ctx decode w d e) ys t + w * v =
        d t + w * ys.foldl _ (v + coefficient ctx t (.aux e.1) * decode e.2)
      rw [← ih d, move]
      simp only [step, send]
      ring
  simpa [eval] using aux xs dst 0

/-- Independent indexed form of the implemented fold. -/
theorem polynomial (h : Eligible witness owner first ws) (decode values : ℕ → F) :
    eval decode values (packed first n) =
      ∑ j : Fin n, values (first + j.val) * decode (2 ^ j.val) := by
  let f := fun e : Entry => values e.1 * decode e.2
  have asSum : eval decode values (packed first n) = ((packed first n).map f).sum := by
    rw [List.sum_eq_foldl, List.foldl_map]
    rfl
  rw [asSum, packed, List.map_ofFn, List.sum_ofFn]
  apply Finset.sum_congr rfl
  intro j _
  change values (first + j.val) * decode (shift j.val) = _
  rw [shift_exact (j.val_lt_of_le h.upper)]

theorem weight_at (h : Eligible witness owner first ws) (ctx : Context F)
    (decode : ℕ → F) (w : F) (dst : Acc F) (j : Fin n) :
    let t := Target.stack (ctx.start + (first + j.val))
    packPass ctx decode w dst (packed first n) t = dst t + w * decode (2 ^ j.val) := by
  dsimp only
  rw [affine, polynomial h, Finset.sum_eq_single_of_mem j (Finset.mem_univ j)]
  · simp [coefficient, pick]
  · intro i _ ne
    have diff : j.val ≠ i.val := fun e => ne (Fin.ext e.symm)
    simp [coefficient, pick, diff]

theorem elsewhere (h : Eligible witness owner first ws) (ctx : Context F)
    (decode : ℕ → F) (w : F) (dst : Acc F) (t : Target)
    (outside : ∀ j : Fin n, t ≠ .stack (ctx.start + (first + j.val))) :
    packPass ctx decode w dst (packed first n) t = dst t := by
  rw [affine, polynomial h]
  simp [coefficient, pick, outside]

/-- Logical instructions after local temporaries have been named by
their uses. A pack replaces only a linear scale/add chain. -/
inductive Op
  | equation (g : Gate)
  | add
  | scale (e : Entry)
  | pack (start width : ℕ)

def equations (ops : List Op) : List Gate :=
  ops.filterMap fun op => match op with
    | .equation g => some g
    | _ => none

def chain (xs : List Entry) : List Op := xs.flatMap fun e => [.scale e, .add]

/-- No extra equations, omissions or reordering in either linear segment. -/
theorem gate_order (before after : List Op) (xs : List Entry) (start width : ℕ) :
    equations (before ++ [.pack start width] ++ after) = equations before ++ equations after ∧
    equations (before ++ chain xs ++ after) = equations before ++ equations after := by
  have empty : equations (chain xs) = [] := by
    induction xs with
    | nil => rfl
    | cons e rest ih => exact ih
  have append (a b : List Op) : equations (a ++ b) = equations a ++ equations b :=
    List.filterMap_append
  simp only [append, empty, show equations [.pack start width] = [] from rfl, List.append_nil,
    and_self]

/-- Contextual equality with the same surrounding gate builders. The
continuation sees the witness value, the column value and every weight. -/
theorem replace (ok : accepts witness owner first ws = true) (embed : B →+* F)
    (base input : ℕ → B) (values : ℕ → F) (ctx : Context F) (w : F) (dst : Acc F)
    (before : List Op) (next : F → F → Acc F → List Op) :
    equations (before ++ [.pack first n] ++ next
      (embed (eval base input (packed first n)))
      (eval (embed ∘ base) values (packed first n))
      (packPass ctx (embed ∘ base) w dst (packed first n))) =
    equations (before ++ chain (expanded ws) ++ next
      (eval (embed ∘ base) (embed ∘ input) (expanded ws))
      (eval (embed ∘ base) values (expanded ws))
      (reversePass ctx (embed ∘ base) w dst (expanded ws))) := by
  have h := accepts_iff.mp ok
  rw [assignment h, columns h, transpose h, (gate_order _ _ (expanded ws) _ _).1,
    (gate_order _ _ _ first n).2]

end Compact.PackOp
