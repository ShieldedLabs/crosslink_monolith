module
public import GkrControl.Run
public import Eq.Agreement
public import FlatTranspose.Forward
/-! The transpose consumes exactly the supplied finite weight prefix.
    Carry operations read [0,10752) and initialization reads [10752,11008). -/
@[expose] public section
namespace RustGkrControl.Physical
open FlatTranspose
noncomputable section
set_option maxHeartbeats 1550000

theorem visit_eq {A : Type} (n : Nat) (f g : Nat → A → A) (a : A)
    (same : ∀ i, i < n → ∀ b, f i b = g i b) : visit n f a = visit n g a := by
  induction n with
  | zero => rfl
  | succ n ih =>
    have next (k : Nat → A → A) : visit (n+1) k a = k n (visit n k a) := by
      simp [visit,List.range_succ]
    rw [next,next,same n (by omega),ih (fun i h => same i (by omega))]

theorem step_eq (w u : Weights) (same : ∀ i, i < 11008 → w i = u i)
    (op : Op) (n : Nat) (validOp : op.bounded n) (a : Store) :
    step n op w a = step n op u a := by
  apply visit_eq
  intro j hj b
  cases op with
  | mix => rfl
  | add x y k =>
    simp only [Op.bounded,Bool.and_eq_true,decide_eq_true_eq] at validOp
    simp only [scatter,same (32*k+j) (by omega)]

theorem reverse_eq (w u : Weights) (same : ∀ i, i < 11008 → w i = u i)
    (ops : List Op) (n : Nat) (legal : valid n ops) (a : Store) :
    reversePass w a n ops = reversePass u a n ops := by
  induction ops generalizing n with
  | nil => rfl
  | cons op rest ih =>
    rw [valid,Bool.and_eq_true] at legal
    rw [reversePass,reversePass,ih (n+1) legal.2,step_eq w u same op n legal.1]

theorem transpose_eq (w u : Weights) (same : ∀ i, i < 11008 → w i = u i) :
    transpose tape state w = transpose tape state u := by
  have pre : initAdj w state = initAdj u state := by
    apply visit_eq
    intro i hi a
    apply visit_eq
    intro j hj b
    simp only [seed,same (336*32+i*32+j) (by omega)]
  rw [transpose,transpose,pre,reverse_eq w u same tape 376 shape.2.1]

end
end RustGkrControl.Physical
