module
public import Lookup.Seen
@[expose] public section
namespace RustEval.Lookup
open FlatProtocol ScalarBridge FatPointer Wiring
open scoped FlatTranspose
noncomputable section

abbrev Amount := E × (Col → E)

def applyAmount (s : Totals) (z : Amount) : Totals :=
  (Vector.ofFn fun b => s.1.get b ^^^ scalar (z.2 b),s.2 ^^^ scalar z.1)

theorem apply_zero (s : Totals) : applyAmount s 0 = s := by
  have z : scalar (0 : E) = 0 := rfl
  apply Prod.ext
  · apply Vector.ext
    intro b hb
    change (Vector.ofFn fun j : Col => s.1.get j ^^^ scalar (0:E))[b] = _
    simp [z,Vector.get_eq_getElem]
  · exact Nat.xor_zero _

theorem apply_add (s : Totals) (x y : Amount) :
    applyAmount (applyAmount s x) y = applyAmount s (x + y) := by
  have a (i j : E) : scalar (i+j) = (scalar i ^^^ scalar j) := plus_eq i j
  apply Prod.ext
  · apply Vector.ext
    intro b hb
    simp [applyAmount,Vector.get_eq_getElem,a,Nat.xor_assoc]
  · simp [applyAmount,a,Nat.xor_assoc]

def delta (r e : Row → E) (c : Col → E) (x : Word) : Amount :=
  let w := r x.row * c x.col
  match x with
  | .fix i j v => (w*v,fun b => hit b j * (w * e i))
  | .copy i j src k =>
    (0,fun b => hit b j * (w * e i) + hit b (output k) * (w * e src))

def total (r e : Row → E) (c : Col → E) (xs : Tape) : Amount :=
  ((dense r c xs).constant,project (dense r c xs) e)

theorem total_nil (r e : Row → E) (c : Col → E) : total r e c [] = 0 := by
  apply Prod.ext
  · rfl
  · funext b
    simp [total,project,dense]

theorem total_cons (r e : Row → E) (c : Col → E) (x : Word) (xs : Tape) :
    total r e c (x :: xs) = delta r e c x + total r e c xs := by
  cases x with
  | fix i j v =>
    apply Prod.ext
    · rfl
    · funext b
      simp [total,delta,Wire.row,Wire.col,dense,project,hit,mul_add,mul_ite,ite_mul,
        Finset.sum_add_distrib]
      rw [mul_comm (e i)]
  | copy i j src k =>
    apply Prod.ext
    · simp [total,delta,dense]
    · funext b
      simp [total,delta,Wire.row,Wire.col,dense,project,hit,mul_add,mul_ite,ite_mul,
        Finset.sum_add_distrib]
      rw [mul_comm (e i),mul_comm (e src)]
end
end RustEval.Lookup
