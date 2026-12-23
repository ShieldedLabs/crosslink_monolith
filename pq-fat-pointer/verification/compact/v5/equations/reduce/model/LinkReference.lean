module
import all Init.Control.State
import all Init.Control.Option
public import LinksProof.Plan

/-! Factor the independent link reader at its two equalities on the native event order. -/
@[expose] public section
namespace Compact.Portable.LinkTape.Lite
open FlatSpec FlatProtocol
open FlatProtocol.Algebra (Point Round Tables)
set_option maxRecDepth 2400
set_option maxHeartbeats 1500000
variable {g : Shape}

def reversePoint (d : Data g) : Point := (d.rounds.map Round.t).reverse
def low (d : Data g) : Point := d.point ++ [0,0,0] ++ reversePoint d
def base (d : Data g) : Point := d.point ++ [0] ++ (reversePoint d).take g.blockLog
def claims (d : Data g) : List (Point × Scalar) :=
  d.values.zipIdx.map fun (v,i) => (base d ++ Algebra.bits g.highLog i,v)

theorem width (d : Data g) : (low d).length = 8 + g.logCalls := by
  simp [low,reversePoint,d.nrounds,d.npoint]
  omega

theorem first_six (d : Data g) : (low d).take 6 = d.point ++ [0] := by
  have h : (d.point ++ [0]).length = 6 := by simp [d.npoint]
  rw [show low d = (d.point ++ [0]) ++ ([0,0] ++ reversePoint d) by
    simp [low,List.append_assoc], ← h, List.take_left]

theorem skip_eight (d : Data g) : (low d).drop 8 = reversePoint d := by
  have h : (d.point ++ [0,0,0]).length = 8 := by simp [d.npoint]
  rw [low,← h,List.drop_left]

theorem lower (d : Data g) :
    (low d).take 6 ++ ((low d).drop 8).take g.blockLog = base d := by
  rw [first_six,skip_eight]
  rfl

theorem upper (d : Data g) :
    (low d).drop (8 + g.blockLog) = (reversePoint d).drop g.blockLog := by
  rw [← List.drop_drop,skip_eight]

def first (d : Data g) (constant : Scalar) (w : Vector Scalar 18) : Bool :=
  Algebra.fold d.rounds constant == Algebra.dot w.toList (d.last.take 18)

def second (d : Data g) : Bool :=
  Algebra.mle d.values ((reversePoint d).drop g.blockLog) == Algebra.mle d.last d.point

/-- The value and padded coordinates passed from the first check to the point verifier. -/
def head (d : Data g) (ev : Option (Scalar × Vector Scalar 18)) : Option (Point × Scalar) := do
  let (c,w) ← ev
  if first d c w then some (low d,Algebra.mle d.last d.point) else none

/-- Consume the coordinates exactly as the point verifier does. -/
def points (g : Shape) (values p : Point) (x : Scalar) : Option (List (Point × Scalar)) :=
  if Algebra.mle values (p.drop (8 + g.blockLog)) == x then
    let b := p.take 6 ++ (p.drop 8).take g.blockLog
    some (values.zipIdx.map fun (v,i) => (b ++ Algebra.bits g.highLog i,v))
  else none

def decision (d : Data g) (ev : Option (Scalar × Vector Scalar 18)) : Option (List (Point × Scalar)) :=
  (head d ev).bind fun (p,x) => points g d.values p x

theorem points_run (d : Data g) :
    points g d.values (low d) (Algebra.mle d.last d.point) =
      if second d then some (claims d) else none := by
  simp only [points,upper,lower,second,claims]
  rfl

theorem decision_run (d : Data g) (ev : Option (Scalar × Vector Scalar 18)) :
    decision d ev = ev.bind fun (c,w) =>
      if first d c w then (if second d then some (claims d) else none) else none := by
  cases ev with
  | none => rfl
  | some cw =>
    obtain ⟨c,w⟩ := cw
    cases h : first d c w <;> simp [decision,head,h,points_run]

variable (tables : Tables) (s : Statement) (r : Roster s) (hints : Bytes) (d : Data g) (es : List Event)

/-- All link events are consumed in their original order. The ring challenges remain untouched. -/
theorem link_run :
    (Algebra.link tables g s r hints).run (d.events ++ es) =
      (decision d (tables.links s r hints d.selector d.columns (reversePoint d))).map
        fun out => (out,d.ring.map Event.challenge ++ es) := by
  have selector := NativeInitial.draw_events d.selector
  have columns := NativeInitial.draw_events d.columns
  have rounds := RustGkrTape.read_layer_events d.rounds
  have last := RustGkrTape.read_value_events d.last
  have point := NativeInitial.draw_events d.point
  have vals := RustGkrTape.read_value_events d.values
  rw [d.nselector] at selector
  rw [d.ncolumns] at columns
  rw [d.nrounds] at rounds
  rw [d.nlast] at last
  rw [d.npoint] at point
  rw [d.nvalues] at vals
  have stopped (xs : List Event) : (failure : Algebra.Read Unit).run xs = none := rfl
  have same (answer : Bool) (xs : List Event) :
      (guard (answer = true) : Algebra.Read Unit).run xs =
        if answer then some ((),xs) else none := by
    cases answer <;> simp [guard,stopped]
  have evaluate (ev : Option (Scalar × Vector Scalar 18)) (xs : List Event) :
      (liftM ev : Algebra.Read (Scalar × Vector Scalar 18)).run xs =
        ev.map fun cw => (cw,xs) := by
    cases ev <;> rfl
  rw [decision_run]
  simp only [Algebra.link,Data.events,Data.front,List.append_assoc,StateT.run_bind,
    selector,columns,rounds,Option.bind_eq_bind,Option.bind,evaluate,← reversePoint.eq_def]
  cases ev : tables.links s r hints d.selector d.columns (reversePoint d) with
  | none => rfl
  | some cw =>
    obtain ⟨c,w⟩ := cw
    cases a : first d c w <;> cases b : second d <;>
      simp only [Option.map,last,same,point,vals,← first.eq_def,← second.eq_def,a,b,
        ite_true,Bool.false_eq_true,ite_false,StateT.run_pure,Option.pure_def,claims,base,List.append_assoc]

theorem eval_none (ev : tables.links s r hints d.selector d.columns (reversePoint d) = none) :
    (Algebra.link tables g s r hints).run (d.events ++ es) = none := by
  rw [link_run,ev]
  rfl

variable {c : Scalar} {w : Vector Scalar 18}

theorem first_reject (ev : tables.links s r hints d.selector d.columns (reversePoint d) = some (c,w))
    (h : first d c w = false) :
    (Algebra.link tables g s r hints).run (d.events ++ es) = none := by
  simp [link_run,decision_run,ev,h]

theorem second_reject (ev : tables.links s r hints d.selector d.columns (reversePoint d) = some (c,w))
    (h : second d = false) :
    (Algebra.link tables g s r hints).run (d.events ++ es) = none := by
  simp [link_run,decision_run,ev,h]

theorem accept (ev : tables.links s r hints d.selector d.columns (reversePoint d) = some (c,w))
    (h₁ : first d c w = true) (h₂ : second d = true) :
    (Algebra.link tables g s r hints).run (d.events ++ es) =
      some (claims d,d.ring.map Event.challenge ++ es) := by
  simp [link_run,decision_run,ev,h₁,h₂]

/-- Index each occurrence, including equal values, before or after word conversion. -/
theorem claims_map {α : Type} (xs : List α) (read : α → Scalar) (h : xs.map read = d.values) :
    xs.zipIdx.map (fun (v,i) => (base d ++ Algebra.bits g.highLog i,read v)) = claims d := by
  unfold claims
  rw [← h]
  suffices ∀ n : Nat,
    (xs.zipIdx n).map (fun (v,i) => (base d ++ Algebra.bits g.highLog i,read v)) =
    ((xs.map read).zipIdx n).map (fun (v,i) => (base d ++ Algebra.bits g.highLog i,v)) from this 0
  clear h
  induction xs with
  | nil => intro n; rfl
  | cons x xs ih =>
    intro n
    simp only [List.map_cons,List.zipIdx_cons,ih]

theorem claim_count : (claims d).length = g.groups := by
  simp [claims,d.nvalues]

end Compact.Portable.LinkTape.Lite
