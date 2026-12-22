module
public import Eval.Guard
public import FlatTranspose.Scatter
@[expose] public section

namespace RustEval
open Aeneas Aeneas.Std Result ScalarBridge FatPointer Wiring
open scoped FlatTranspose
noncomputable section

abbrev Word := Wire E 561
abbrev Tape := List Word
abbrev Key := Vec 4#usize U64
abbrev Grid := Vec 561#usize E
abbrev Own := Vec 18#usize E
abbrev Coeff := Vec 18#usize Deferred.Acc
abbrev Copies := Vec 4#usize Coeff

def embed (v : U64) : E := ⟨v,0#u64,0#u64⟩

theorem by_base (x : E) (v : U64) : Deferred.finish (Deferred.byBase x v) = x * embed v := by
  apply scalar_inj
  change _ = scalar (times x (embed v))
  rw [Deferred.byBase_eq,times_scalar]
  simp [embed,scalar]

theorem by_product (x y : E) : Deferred.finish (ops.product x y) = x * y :=
  RustYmm.result_times (RustXmm.toY (RustMixed.toX x)) (RustXmm.toY (RustMixed.toX y))

def keyFixed (s : Evaluation) (j : Col) : E :=
  if h : j.val < 4 then s.key_weight * embed (get s.repeated_key ⟨j.val,h⟩) else 0

def keyOwn (s : Evaluation) (j : Col) : E :=
  if j.val < 4 then s.key_diagonal else 0

def accounts (s : Evaluation) : Stream E :=
  ⟨fun b => Deferred.finish (get s.fixed b) + keyFixed s b,
   fun b => get s.own b + keyOwn s b,
   fun k b => Deferred.finish (get (get s.copies k) b)⟩

structure Accounts (r e : Row → E) (xs : Tape) (s : Evaluation) : Prop where
  random : ∀ i : Row, get s.random i = r i
  eq : ∀ i : Row, get s.eq i = e i
  diag : ∀ i : Row, get s.diagonal i = r i * e i
  fixed : ∀ j : Col, (accounts s).fixed j = (stream r e xs).fixed j
  own : ∀ j : Col, (accounts s).own j = (stream r e xs).own j
  copies : ∀ k : Lane, ∀ j : Col, (accounts s).copies k j = (stream r e xs).copies k j

def stamped (xs : Tape) := (xs.reverse.map WireGuard.slot).foldl WireGuard.mark WireGuard.empty

structure Recorded (r e : Row → E) (xs : Tape) (s : Evaluation) : Prop extends Accounts r e xs s where
  tracked : guard s.destinations = stamped xs

variable {r e : Row → E} {xs : Tape} {s : Evaluation}

def bump (a : Own) (j : Col) (x : E) := put a j (get a j + x)

theorem bump_get (a : Own) (j b : Col) (x : E) :
    get (bump a j x) b = hit b j * x + get a b := by
  simp only [bump,get_put,hit]
  by_cases h : b = j <;> simp [h, add_comm]

def setFixed (s : Evaluation) (i : Row) (j : Col) (v : U64) :=
  if v != 0#u64 then
    put s.fixed j (Deferred.merge (get s.fixed j) (Deferred.byBase (get s.random i) v))
  else s.fixed

theorem fixed_get (s : Evaluation) (i : Row) (j b : Col) (v : U64) :
    Deferred.finish (get (setFixed s i j v) b) =
      hit b j * (get s.random i * embed v) + Deferred.finish (get s.fixed b) := by
  by_cases h : v = 0#u64
  · have hv : embed v = 0 := by subst v; rfl
    rw [hv]
    simp [setFixed,h]
  · have hv : (v != 0#u64) = true := bne_iff_ne.mpr h
    simp only [setFixed,hv,ite_true,get_put,hit]
    by_cases hb : b = j
    · subst b
      simp only [ite_true,Deferred.finish_merge,by_base,one_mul]
      exact add_comm _ _
    · simp [hb]

def fixedStep (s : Evaluation) (i : Row) (j : Col) (v : U64) (d : Destinations) :=
  { s with own := bump s.own j (get s.diagonal i), fixed := setFixed s i j v, destinations := d }

theorem fixed_step (h : Accounts r e xs s) (i : Row) (j : Col) (v : U64) (d : Destinations) :
    Accounts r e (.fix i j (embed v) :: xs) (fixedStep s i j v d) := by
  refine ⟨h.random,h.eq,h.diag,?_,?_,h.copies⟩
  · intro b
    change Deferred.finish (get (setFixed s i j v) b) + keyFixed s b = _
    rw [fixed_get,h.random,add_assoc]
    exact congrArg (_ + ·) (h.fixed b)
  · intro b
    change get (bump s.own j (get s.diagonal i)) b + keyOwn s b = _
    rw [bump_get,h.diag,add_assoc]
    exact congrArg (_ + ·) (h.own b)

def zeroStep (s : Evaluation) (i : Row) (j : Col) :=
  { s with own := bump s.own j (get s.diagonal i) }

theorem zero_step (h : Accounts r e xs s) (i : Row) (j : Col) :
    Accounts r e (.fix i j 0 :: xs) (zeroStep s i j) := by
  have hv := fixed_step h i j 0#u64 s.destinations
  simp only [fixedStep, setFixed, bne_self_eq_false, Bool.false_eq_true, ite_false] at hv
  exact hv

def addCross (a : Copies) (j : Col) (k : Lane) (u : Deferred.Acc) :=
  put a k (put (get a k) j (Deferred.merge (get (get a k) j) u))

def copyStep (s : Evaluation) (i : Row) (j : Col) (src : Row) (k : Lane) :=
  { s with
    own := bump s.own j (get s.diagonal i)
    copies := addCross s.copies j k (ops.product (get s.random i) (get s.eq src)) }

theorem copy_step (h : Accounts r e xs s) (i : Row) (j : Col) (src : Row) (k : Lane) :
    Accounts r e (.copy i j src k :: xs) (copyStep s i j src k) := by
  refine ⟨h.random,h.eq,h.diag,h.fixed,?_,?_⟩
  · intro b
    change get (bump s.own j (get s.diagonal i)) b + keyOwn s b = _
    rw [bump_get,h.diag,add_assoc]
    exact congrArg (_ + ·) (h.own b)
  · intro l b
    simp only [stream,← h.copies,copyStep,accounts,addCross,get_put,hit]
    by_cases hl : l = k
    · subst l
      by_cases hb : b = j
      · subst b
        simp only [ite_true,get_put,one_mul,Deferred.finish_merge,by_product,h.random,h.eq]
        exact add_comm _ _
      · simp [hb,get_put]
    · simp [hl]
end
end RustEval
