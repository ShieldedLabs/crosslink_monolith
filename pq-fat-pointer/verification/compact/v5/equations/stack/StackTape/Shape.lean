module
import all Init.Control.State
import all Init.Control.Option
import all TapeSchedule
import all WhirEvents
public import StackTape.Funs

/-! Split the independent front trace after rho, the selector and the
    three coefficients and challenge of each compression round. Keep
    the exact start of the remaining gate, packing and linking reads. -/
@[expose] public section
namespace RustStackTape
open Compact.Portable Compact.Portable.NativeInitial
open FlatSpec FlatProtocol WhirTape
set_option maxHeartbeats 1600000
set_option maxRecDepth 2300

structure Row where
  a : Scalar
  b : Scalar
  c : Scalar
  t : Scalar

def events (r : Row) : List Event :=
  [.value r.a,.value r.b,.value r.c,.challenge r.t]

private theorem row : Emits (do readScalars 3; draw 1) events := by
  intro c d h
  obtain ⟨_,b,step,later⟩ := steps h
  obtain ⟨xs,len,eq⟩ := WhirTape.values step
  rw [TapeOod.draw_run] at later
  obtain ⟨ys,size,draw⟩ := WhirTape.draws 1 b
  rw [(Prod.mk.inj (Option.some.inj later)).2] at draw
  have fields : ∃ a b c, xs = [a,b,c] := ⟨_,_,_,List.eq_getElem_of_length_eq_three xs len⟩
  obtain ⟨a,y,z,rfl⟩ := fields
  obtain ⟨t,rfl⟩ := List.length_eq_one_iff.mp size
  exact ⟨⟨a,y,z,t⟩,eq.then_ draw⟩

theorem rounds_three {n : Nat} {c d : Cursor}
    (h : (FlatProtocol.rounds n 3).run c = some ((),d)) :
    ∃ xs : List Row, xs.length = n ∧ Delta c d (xs.flatMap events) := by
  apply WhirTape.repeat_emits row n
  simpa only [FlatProtocol.rounds,TapeSchedule.repeatWalk,bind_assoc,pure_bind] using h

def later (g : Shape) : Walk Unit := do
  FlatProtocol.rounds 14 2
  readScalars 3
  draw 4
  readScalars 2
  draw 1
  FlatProtocol.rounds 8 2
  readScalars 64
  draw 64
  FlatProtocol.rounds g.highLog 2
  readScalars 64
  draw (g.logCalls + 18)
  FlatProtocol.rounds g.logCalls 2
  readScalars 32
  draw 5
  readScalars g.groups
  draw 17

theorem later_segment {roots : WhirFlow.Roots} (g : Shape) : Segment roots (later g) := by
  unfold later
  refine (NativeInitial.rounds 14 2).follow ?_
  refine (NativeInitial.values 3).follow ?_
  refine (NativeInitial.draws 4).follow ?_
  refine (NativeInitial.values 2).follow ?_
  refine (NativeInitial.draws 1).follow ?_
  refine (NativeInitial.rounds 8 2).follow ?_
  refine (NativeInitial.values 64).follow ?_
  refine (NativeInitial.draws 64).follow ?_
  refine (NativeInitial.rounds g.highLog 2).follow ?_
  refine (NativeInitial.values 64).follow ?_
  refine (NativeInitial.draws (g.logCalls + 18)).follow ?_
  refine (NativeInitial.rounds g.logCalls 2).follow ?_
  refine (NativeInitial.values 32).follow ?_
  refine (NativeInitial.draws 5).follow ?_
  refine (NativeInitial.values g.groups).follow ?_
  exact NativeInitial.draws 17

def emitted (rho : Scalar) (selector : Algebra.Point) (messages : List Row) : List Event :=
  .challenge rho :: (selector.map Event.challenge ++ messages.flatMap events)

structure Cut (g : Shape) (b last middle : Cursor) (all pre tail : List Event) : Prop where
  split : all = pre ++ tail
  reached : ∀ roots, WhirFlow.Flow roots b pre middle
  clear : middle.ground = none
  run : (later g).run middle = some ((),last)
  next : ∀ roots, WhirFlow.Flow roots middle tail last

variable {k : Nat} {seed raw root : Bytes} {earlier : List Event}
    {b last : Cursor} {digest : Root} {z : Aeneas.Std.alloc.vec.Vec ReaderNonce.E}
    {x : ReaderNonce.E} {rest : List Event}

theorem split_at (h : Observed k seed raw root earlier digest z x b last rest) :
    ∃ rho, ∃ selector : Algebra.Point, ∃ msgs : List Row, ∃ middle tail, selector.length = (shape k).logCalls ∧
      msgs.length = (shape k).logCalls ∧
      Cut (shape k) b last middle rest (emitted rho selector msgs) tail := by
  let g := shape k
  have run : (do draw (1+g.logCalls); FlatProtocol.rounds g.logCalls 3; later g).run b =
      some ((),last) := h.constraints
  obtain ⟨_,a,initial,second⟩ := steps run
  obtain ⟨_,middle,walk,left⟩ := steps second
  have clean := (WhirFlow.travelOpening (roots := fun _ => []) (by rfl) h.opened).2
  have first := fun roots => NativeInitial.draws (roots := roots) _ _ _ clean initial
  have rounds := fun roots => NativeInitial.rounds (roots := roots) _ _ _ _ (first roots).2 walk
  have post := fun roots => later_segment (roots := roots) g _ _ (rounds roots).2 left
  obtain ⟨xs,n,read⟩ := WhirTape.draws (1+g.logCalls) b
  rw [TapeOod.draw_run] at initial
  rw [(Prod.mk.inj (Option.some.inj initial)).2] at read
  obtain ⟨msgs,count,seen⟩ := rounds_three walk
  obtain ⟨⟨tail,flow⟩,_⟩ := post (fun _ => [])
  cases xs with
  | nil => simp at n
  | cons rho selector =>
    have picked : selector.length = g.logCalls := by simp only [List.length_cons] at n; omega
    have before : Delta b middle (emitted rho selector msgs) := read.then_ seen
    have full : Delta b last rest := h.order.symm.trans h.split
    have eq := List.append_cancel_left (full.symm.trans (before.then_ flow.events))
    exact ⟨rho,selector,msgs,middle,tail,picked,count,eq,
      fun roots => ((first roots).then_ (rounds roots)).emit before,
      (rounds (fun _ => [])).2,left,fun roots => (post roots).emit flow.events⟩

end RustStackTape
