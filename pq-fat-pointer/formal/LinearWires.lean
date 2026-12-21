module

public import Compression

@[expose] public section

/-! The sumcheck takes differences **before** evaluating the linear forms.
    This file checks that order for the Boolean compression schedule,
    including arbitrary supplied carries and outputs. Products are taken
    only after this linear evaluation. -/
namespace FatPointer.Blake3

def xorVec {n : ℕ} (x y : Vector Word n) : Vector Word n :=
  Vector.ofFn fun i => x.get i ^^^ y.get i

theorem word_at {α : Type} {n : ℕ} (x : Vector α n) (i : Fin n) : x.get i = x[i.val] := rfl

theorem xor_get {n : ℕ} (a b : Vector Word n) (i : Fin n) :
    (xorVec a b).get i = (a.get i ^^^ b.get i) := by
  simp [xorVec, word_at]

theorem xor_set (s t : State) (i : Fin 16) (x y : Word) :
    (xorVec s t).set i (x ^^^ y) = xorVec (s.set i x) (t.set i y) := by
  apply Vector.ext
  intro j hj
  simp only [xorVec, word_at, Vector.getElem_ofFn, Vector.getElem_set]
  split <;> rfl

theorem xor_rotate (x y : Word) (r : ℕ) :
    (x ^^^ y).rotateRight r = (x.rotateRight r ^^^ y.rotateRight r) := by
  apply BitVec.eq_of_getLsbD_eq
  intro i hi
  simp only [BitVec.getLsbD_xor, BitVec.getLsbD_rotateRight, hi, decide_true, Bool.true_and]
  split <;> rfl

def xorWire (a b : Wire) : Wire := ⟨a.x ^^^ b.x, a.y ^^^ b.y, a.z ^^^ b.z⟩

theorem xor_addWire (x y c u v d : Word) :
    xorWire (addWire x y c) (addWire u v d) = addWire (x ^^^ u) (y ^^^ v) (c ^^^ d) := by
  simp only [xorWire, addWire, BitVec.shiftLeft_xor_distrib, Wire.mk.injEq]
  exact ⟨by ac_rfl, by ac_rfl, by ac_rfl⟩

theorem xor_sum (x y c u v d : Word) :
    ((x ^^^ u) ^^^ ((c ^^^ d) <<< 1) ^^^ (y ^^^ v)) =
    ((x ^^^ (c <<< 1) ^^^ y) ^^^ (u ^^^ (d <<< 1) ^^^ v)) := by
  rw [BitVec.shiftLeft_xor_distrib]
  ac_rfl

theorem xor_output (a b x y : Digest) :
    List.zipWith xorWire (outputWires a x) (outputWires b y) =
      outputWires (xorVec a b) (xorVec x y) := by
  unfold outputWires
  generalize List.finRange 8 = indices
  induction indices with
  | nil => rfl
  | cons i is ih =>
    simp only [List.map_cons, List.zipWith_cons_cons, ih, List.cons.injEq, and_true,
      xorWire, Wire.mk.injEq, xor_get]
    exact ⟨rfl, rfl, by ac_rfl⟩

/-- Relate two programs and the one operating on their XOR. For each
    addition the relation holds for arbitrary reconstructed sums. -/
inductive Correspond : {n m k : ℕ} → Program n → Program m → Program k → Prop
  | done (x y : Digest) : Correspond (.done x) (.done y) (.done (xorVec x y))
  | add {n m k : ℕ} (x y u v : Word) {f : Word → Program n} {g : Word → Program m}
      {h : Word → Program k} (next : ∀ a b, Correspond (f a) (g b) (h (a ^^^ b))) :
      Correspond (.add x y f) (.add u v g) (.add (x ^^^ u) (y ^^^ v) h)

theorem Correspond.wires {n m k : ℕ} {a : Program n} {b : Program m} {c : Program k}
    (rel : Correspond a b c) (cs ds : List Word) (x y : Digest) :
    List.zipWith xorWire (a.wires cs x) (b.wires ds y) =
      c.wires (List.zipWith (· ^^^ ·) cs ds) (xorVec x y) := by
  induction rel generalizing cs ds with
  | done => exact xor_output ..
  | add _ _ _ _ _ ih =>
    cases cs <;> cases ds <;>
      simp only [Program.wires, List.zipWith_nil_left, List.zipWith_nil_right,
        List.zipWith_cons_cons, xor_addWire, xor_sum, ih]

theorem xor_digest (s t : State) :
    digest (xorVec s t) = xorVec (digest s) (digest t) := by
  apply Vector.ext
  intro i hi
  simp only [digest, xorVec, word_at, Vector.getElem_ofFn]
  ac_rfl

theorem xor_mixD (s t : State) (op : Half) (x y : Word) :
    mixD (xorVec s t) op (x ^^^ y) = (mixD s op x ^^^ mixD t op y) := by
  unfold mixD
  rw [xor_get, ← xor_rotate]
  congr 1
  ac_rfl

theorem xor_update (s t : State) (op : Half) (a c b d : Word) :
    update (xorVec s t) op (a ^^^ b) (c ^^^ d) = xorVec (update s op a c) (update t op b d) := by
  have h : ((s.get op.b ^^^ t.get op.b) ^^^ (c ^^^ d)).rotateRight op.rb =
      ((s.get op.b ^^^ c).rotateRight op.rb ^^^ (t.get op.b ^^^ d).rotateRight op.rb) := by
    rw [← xor_rotate]
    congr 1
    ac_rfl
  simp only [update, xor_get, xor_mixD, h, xor_set]

/-- All three schedules use the same state indices and rotations. -/
inductive Plans : List Half → List Half → List Half → Prop
  | nil : Plans [] [] []
  | cons {xs ys zs : List Half} (p : Half) (v : Word) (tail : Plans xs ys zs) :
      Plans (p :: xs) ({p with m := v} :: ys) ({p with m := p.m ^^^ v} :: zs)

theorem Plans.append {xs ys zs xs' ys' zs' : List Half}
    (a : Plans xs ys zs) (b : Plans xs' ys' zs') :
    Plans (xs ++ xs') (ys ++ ys') (zs ++ zs') := by
  induction a with
  | nil => exact b
  | cons p v _ ih => exact Plans.cons p v ih

theorem g_plans (a b c d : Fin 16) (x y u v : Word) :
    Plans (g a b c d x y) (g a b c d u v) (g a b c d (x ^^^ u) (y ^^^ v)) := by
  exact Plans.cons ⟨a, b, c, d, x, 16, 12⟩ u
    (Plans.cons ⟨a, b, c, d, y, 8, 7⟩ v Plans.nil)

theorem round_plans (x y : State) :
    Plans (roundPlan x) (roundPlan y) (roundPlan (xorVec x y)) := by
  simp only [roundPlan, xorVec, Vector.getElem_ofFn, word_at]
  repeat' first | apply Plans.append | apply g_plans

theorem rounds_plans (n : ℕ) (x y : State) :
    Plans (rounds n x) (rounds n y) (rounds n (xorVec x y)) := by
  induction n generalizing x y with
  | zero => exact Plans.nil
  | succ n ih =>
    have perm : permutation.map (xorVec x y).get =
        xorVec (permutation.map x.get) (permutation.map y.get) := by
      apply Vector.ext
      intro i hi
      simp [xorVec, word_at]
    simp only [rounds, perm]
    exact Plans.append (round_plans x y) (ih ..)

theorem Plans.schedule_rel {xs ys zs : List Half} (plans : Plans xs ys zs) (s t : State) :
    Correspond (schedule xs s) (schedule ys t) (schedule zs (xorVec s t)) := by
  induction plans generalizing s t with
  | nil =>
    simp only [schedule, xor_digest]
    exact Correspond.done ..
  | cons p v _ ih =>
    simp only [schedule, xor_get]
    apply Correspond.add
    intro ab uv
    apply Correspond.add
    intro a b
    have h (w : Word) (s : State) (x : Word) : mixD s {p with m := w} x = mixD s p x := rfl
    rw [h, h, xor_mixD]
    apply Correspond.add
    intro c d
    have e (w : Word) (s : State) (x y : Word) : update s {p with m := w} x y = update s p x y := rfl
    rw [e, e, xor_update]
    exact ih ..

theorem xor_append {n m : ℕ} (a b : Vector Word n) (x y : Vector Word m) :
    xorVec (a ++ x) (b ++ y) = xorVec a b ++ xorVec x y := by
  apply Vector.ext
  intro i hi
  simp only [xorVec, word_at, Vector.getElem_ofFn, Vector.getElem_append]
  split <;> rfl

/-- The four IV words cancel when both input rows are active. -/
theorem xor_initial (x y : Block) :
    xorVec (initial x) (initial y) =
      xorVec x.key y.key ++ Vector.replicate 4 (0 : Word) ++ xorVec x.control y.control := by
  have zero (u : Vector Word 4) : xorVec u u = Vector.replicate 4 (0 : Word) := by
    apply Vector.ext
    intro i hi
    simp [xorVec]
  unfold initial
  rw [xor_append, xor_append, zero]

/-- Evaluate one combined input with the XOR of the two IV selectors. -/
theorem wires_xor (x y : Block) (cs ds : List Word) (a b : Digest) :
    List.zipWith xorWire (wires x cs a) (wires y ds b) =
    (schedule (rounds 7 (xorVec x.message y.message)) (xorVec (initial x) (initial y))).wires
      (List.zipWith (· ^^^ ·) cs ds) (xorVec a b) :=
  ((rounds_plans 7 x.message y.message).schedule_rel (initial x) (initial y)).wires cs ds a b

end FatPointer.Blake3
