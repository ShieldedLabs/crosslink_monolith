module
public import Stack.Prefix
public import Batteries.Control.Lemmas
@[expose] public section
namespace RustStackIntro
set_option maxHeartbeats 1500000
open FlatProtocol
open RustReduction (value)

def refEvent (m : Message) : List FlatProtocol.Event :=
  [.value (value m.a), .value (value m.b), .value (value m.c), .challenge (value m.t)]

def specification (selector : List Scalar) (claim : Scalar) (calls : Algebra.Point) :
    Algebra.Read (Scalar × Algebra.Point) := do
  let mut state := (claim, calls)
  for r in selector do
    let a ← Algebra.value
    let b ← Algebra.value
    let c ← Algebra.value
    guard (state.1 == (a ^^^ Algebra.mul r (b ^^^ c)))
    let t ← Algebra.sample
    state := (Algebra.poly [a,b,c] t, t :: state.2)
  return state

theorem ref_rounds (ms : List Message) (rs : List ops.F192) (claim : Scalar)
    (calls : Algebra.Point) (tail : List FlatProtocol.Event) (shape : rs.length = ms.length) :
    (specification (rs.map value) claim calls).run (ms.flatMap refEvent ++ tail) =
      ((checked rs ms claim).1.map fun (points, final) =>
        ((final, (points.map value).reverse ++ calls), tail)) := by
  induction ms generalizing rs claim calls with
  | nil =>
    have empty : rs = [] := List.length_eq_zero_iff.mp shape
    subst rs
    rfl
  | cons m ms ih =>
    cases rs with
    | nil => simp at shape
    | cons r rs =>
      have n : rs.length = ms.length := by simpa using shape
      by_cases test : claim = m.check r
      · have valid : claim = value m.a ^^^ Algebra.mul (value r) (value m.b ^^^ value m.c) := test
        have next := ih rs m.eval (value m.t :: calls) n
        simp [specification, Algebra.value, Algebra.sample, Algebra.pop, Message.eval] at next
        simpa [specification, List.forIn_cons, refEvent, Algebra.value, Algebra.sample, Algebra.pop,
          StateT.run_bind, StateT.run_get, StateT.run_set, StateT.run_pure, checked, test, valid,
          Message.check, RustReduction.roundEquation, Message.eval, Function.comp_def, List.append_assoc]
          using next
      · have invalid : ¬claim = value m.a ^^^ Algebra.mul (value r) (value m.b ^^^ value m.c) := test
        have failed (events : List FlatProtocol.Event) :
            (failure : Algebra.Read Unit).run events = none := by
          change (StateT.failure : Algebra.Read Unit).run events = none
          rw [← show (failure : Algebra.Read Unit) = StateT.failure from rfl, StateT.run_failure]
          rfl
        simp [specification, List.forIn_cons, refEvent, Algebra.value, Algebra.sample, Algebra.pop,
          StateT.run_bind, StateT.run_get, StateT.run_set, StateT.run_pure, checked, invalid,
          Message.check, RustReduction.roundEquation, failed]

end RustStackIntro
