module

public import Compression
public import Mathlib.Algebra.BigOperators.Fin

/-!
# Ordered BLAKE3 calls with explicit carry constraints

The program supplies the next block *before* asking for an answer.
A row must contain that block, 336 carry words, and an answer satisfying
all the modeled wire equations. Later calls can depend on earlier answers.
This is a full-information trace for an application witness. It abstracts
neither a commitment nor a polynomial opening and verifies no compact proof.
-/

@[expose] public section
namespace HashTranscript
open FatPointer.Blake3

/-- One complete padded compression, including the public control words. -/
structure Call where
  input : Block
  output : Digest

def Call.honest (b : Block) : Call := ⟨b, compress b⟩

structure Row where
  call : Call
  carry : List Word

def Call.fill (c : Call) : Row := ⟨c, carries c.input⟩

def Row.satisfies (r : Row) : Prop :=
  r.carry.length = 336 ∧ ∀ w ∈ wires r.call.input r.carry r.call.output, w.holds

theorem Row.determined (r : Row) (input : Block) :
    r.call.input = input ∧ r.satisfies ↔ r = (Call.honest input).fill := by
  rcases r with ⟨⟨b, out⟩, cs⟩
  change b = input ∧ (cs.length = 336 ∧ ∀ w ∈ wires b cs out, w.holds) ↔ _
  rw [wires_iff]
  constructor
  · rintro ⟨rfl, rfl, rfl⟩
    rfl
  · intro eq
    cases eq
    exact ⟨rfl, rfl, rfl⟩

/-- A finite adaptive computation. No address is inferred from the
    witness row being checked. The continuation receives only its answer. -/
inductive Plan (α : Type) where
  | done (result : α)
  | ask (input : Block) (next : Digest → Plan α)

namespace Plan
variable {α β : Type}

def eval : Plan α → α
  | .done x => x
  | .ask b next => (next (compress b)).eval

def calls : Plan α → List Call
  | .done _ => []
  | .ask b next => Call.honest b :: (next (compress b)).calls

def rows (p : Plan α) : List Row := p.calls.map Call.fill

/-- The verifier of a disclosed trace uses the supplied answers in its
    continuations and consumes exactly one row at each request. -/
def Checks : Plan α → List Row → α → Prop
  | .done result, rs, out => rs = [] ∧ out = result
  | .ask _ _, [], _ => False
  | .ask b next, r :: rs, out =>
    (r.call.input = b ∧ r.satisfies) ∧ (next r.call.output).Checks rs out

/-- The only satisfying row sequence and result are the honest ones.
    This uses the existing wire theorem separately at each adaptive call. -/
theorem checks_iff (p : Plan α) (rs : List Row) (out : α) :
    p.Checks rs out ↔ rs = p.rows ∧ out = p.eval := by
  induction p generalizing rs with
  | done x => simp [Checks, rows, calls, eval]
  | ask b next ih =>
    cases rs with
    | nil => simp [Checks, rows, calls]
    | cons r rs =>
      rw [Checks, Row.determined]
      constructor
      · rintro ⟨rfl, ok⟩
        obtain ⟨rest, result⟩ := (ih _ _).mp ok
        exact ⟨congrArg (List.cons _) rest, result⟩
      · rintro ⟨same, result⟩
        rw [rows, calls, List.map_cons, List.cons.injEq] at same
        obtain ⟨eq, rest⟩ := same
        subst r
        exact ⟨rfl, (ih _ _).mpr ⟨rest, result⟩⟩

theorem honest (p : Plan α) : p.Checks p.rows p.eval :=
  (p.checks_iff ..).mpr ⟨rfl, rfl⟩

theorem exists_rows (p : Plan α) (out : α) :
    (∃ rs, p.Checks rs out) ↔ out = p.eval := by simp [checks_iff]

def cost (p : Plan α) : Nat := p.calls.length

theorem length_of_checks {p : Plan α} {rs : List Row} {out : α}
    (h : p.Checks rs out) : rs.length = p.cost := by
  rw [((checks_iff ..).mp h).1, rows, List.length_map, cost]

def bind (p : Plan α) (f : α → Plan β) : Plan β :=
  match p with
  | .done x => f x
  | .ask b next => .ask b fun y => (next y).bind f

def map (p : Plan α) (f : α → β) : Plan β := p.bind fun x => .done (f x)

@[simp] theorem eval_done (x : α) : (done x).eval = x := rfl
@[simp] theorem cost_done (x : α) : (done x).cost = 0 := rfl

@[simp] theorem eval_bind (p : Plan α) (f : α → Plan β) :
    (p.bind f).eval = (f p.eval).eval := by
  induction p with
  | done => rfl
  | ask b next ih => exact ih _

theorem calls_bind (p : Plan α) (f : α → Plan β) :
    (p.bind f).calls = p.calls ++ (f p.eval).calls := by
  induction p with
  | done => rfl
  | ask b next ih =>
    rw [bind, calls, calls, List.cons_append, ih, eval]

@[simp] theorem cost_bind (p : Plan α) (f : α → Plan β) :
    (p.bind f).cost = p.cost + (f p.eval).cost := by
  simp only [cost, calls_bind, List.length_append]

@[simp] theorem eval_map (p : Plan α) (f : α → β) : (p.map f).eval = f p.eval := by
  rw [map, eval_bind, eval_done]

@[simp] theorem cost_map (p : Plan α) (f : α → β) : (p.map f).cost = p.cost := by
  rw [map, cost_bind, cost_done, Nat.add_zero]

/-- Use direct pattern matching. An eager interpreter evaluates the unused
    induction argument of nested Fin.cases at every preceding index. -/
def prepend {n : Nat} (first : α) (rest : Fin n → α) : Fin (n+1) → α
  | ⟨0, _⟩ => first
  | ⟨i+1, h⟩ => rest ⟨i, Nat.lt_of_succ_lt_succ h⟩

/-- Evaluate each index exactly once in increasing order. Accessing the
    resulting table later does not issue additional queries. -/
def table : {n : Nat} → (Fin n → Plan α) → Plan (Fin n → α)
  | 0, _ => .done Fin.elim0
  | n+1, f => (f 0).bind fun first =>
    (table (n := n) fun i => f i.succ).map fun rest => prepend first rest

@[simp] theorem eval_table {n : Nat} (f : Fin n → Plan α) :
    (table f).eval = fun i => (f i).eval := by
  induction n with
  | zero => funext i; exact Fin.elim0 i
  | succ n ih =>
    rw [table, eval_bind, eval_map, ih]
    funext i
    cases i using Fin.cases <;> rfl

theorem cost_table {n : Nat} (f : Fin n → Plan α) :
    (table f).cost = ∑ i, (f i).cost := by
  induction n with
  | zero => simp [table]
  | succ n ih => rw [table, cost_bind, cost_map, ih, Fin.sum_univ_succ]

theorem cost_uniform {n fixed : Nat} (f : Fin n → Plan α)
    (h : ∀ i, (f i).cost = fixed) : (table f).cost = n * fixed := by
  simp [cost_table, h]

def fold (step : α → β → Plan α) (x : α) : List β → Plan α
  | [] => .done x
  | i :: rest => (step x i).bind fun y => fold step y rest

@[simp] theorem eval_fold (step : α → β → Plan α) (x : α) (xs : List β) :
    (fold step x xs).eval = xs.foldl (fun y i => (step y i).eval) x := by
  induction xs generalizing x with
  | nil => rfl
  | cons i xs ih => rw [fold, eval_bind, ih, List.foldl_cons]

theorem cost_fold (step : α → β → Plan α) (x : α) (xs : List β)
    (one : ∀ y i, (step y i).cost = 1) : (fold step x xs).cost = xs.length := by
  induction xs generalizing x with
  | nil => rfl
  | cons i xs ih => rw [fold, cost_bind, one, ih, List.length_cons, Nat.add_comm]

end Plan
end HashTranscript
