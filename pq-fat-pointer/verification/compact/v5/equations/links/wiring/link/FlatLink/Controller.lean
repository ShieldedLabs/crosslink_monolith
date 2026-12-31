module
public import FlatLink.Events
@[expose] public section
namespace FlatLink
open FlatProtocol FlatProtocol.Algebra FlatSpec
noncomputable section

abbrev Evaluate := Point → Point → Point → Option (Scalar × Vector Scalar 18)
abbrev Claims := List (Point × Scalar)

/-- The five sampled coordinates are resized to eight with zeros.
Call-round challenges are reversed only for the equality point. -/
def verifyDot (log : Nat) (evaluate : Point → Option (Scalar × Vector Scalar 18)) :
    Read (Point × Scalar) := do
  let rounds ← layer log
  let point := (rounds.reverse.map Round.t)
  let (constant,w) ← liftM (evaluate point)
  let claim := rounds.foldl (fun z r => r.a ^^^ mul r.t (z ^^^ r.c ^^^ mul r.t r.c)) constant
  let last ← many 32 value
  guard (claim == dot w.toList (last.take 18))
  let low ← many 5 sample
  let total := dot (table low) last
  return (low ++ [0,0,0] ++ point,total)

def verify (log : Nat) (evaluate : Evaluate) : Read (Point × Scalar) := do
  let rand ← many log sample
  let columns ← many 18 sample
  verifyDot log (fun p => evaluate rand columns p)

def grouped (values eq : Point) : Scalar :=
  Algebra.sum (List.zipWith (fun x w => mul w x) values eq)

theorem grouped_dot (values eq : Point) : grouped values eq = dot eq values := by
  unfold grouped dot
  apply congrArg Algebra.sum
  induction values generalizing eq with
  | nil => simp
  | cons x xs ih => cases eq <;> simp [ih]

/-- The parser takes both link components from the final pair. It
reads the block openings only after the packed 18-column check passed. -/
def verifyPoints (g : Shape) (point : Point) (expected : Scalar) : Read Claims := do
  let values ← many g.groups value
  let low := point.take 6 ++ (point.drop 8).take g.blockLog
  let eq := table (point.drop (8+g.blockLog))
  guard (grouped values eq == expected)
  return values.zipIdx.map fun (v,i) => (low ++ bits g.highLog i,v)

def controller (g : Shape) (evaluate : Evaluate) : Read Claims := do
  let (point,total) ← verify g.logCalls evaluate
  verifyPoints g point total

theorem low_layout (q p : Point) (n : Nat) (hq : q.length = 5) :
    let packed := q ++ [0,0,0] ++ p
    packed.take 6 ++ (packed.drop 8).take n = q ++ [0] ++ p.take n ∧
    packed.drop (8+n) = p.drop n := by
  have hz : (q ++ [0,0,0]).length = 8 := by simp [hq]
  have low : (q ++ [0,0,0]).take 6 = q ++ [0] := by
    rw [List.take_append,List.take_of_length_le (by omega),hq]
    rfl
  dsimp only
  rw [List.take_append_of_le_length (by omega),low,List.drop_append,List.drop_eq_nil_of_le (by omega),
    hz, Nat.sub_self, List.drop_zero, List.nil_append, List.drop_append,
    List.drop_eq_nil_of_le (by omega), hz, Nat.add_sub_cancel_left, List.nil_append]
  exact ⟨rfl,rfl⟩

theorem points_correct (g : Shape) (fit : Fits g) (p last q : Point)
    (hp : p.length = g.logCalls) (hl : last.length = 32) (hq : q.length = 5) :
    verifyPoints g (q ++ [0,0,0] ++ p) (dot (table q) last) =
      (do let values ← many g.groups value
          guard (mle values (p.drop g.blockLog) == mle last q)
          return values.zipIdx.map fun (v,i) => (q ++ [0] ++ p.take g.blockLog ++ bits g.highLog i,v)) := by
  have hs := low_layout q p g.blockLog hq
  dsimp only at hs
  unfold verifyPoints
  apply read_congr
  intro values es rest h
  have hv := many_length _ _ _ _ _ h
  have he : values.length ≤ 2^(p.drop g.blockLog).length := by
    rw [List.length_drop,hp,hv]
    exact fit.2
  simp only [hs.1, hs.2, grouped_dot, dot_table _ _ he, dot_table q last (by rw [hl,hq]; decide)]

/-- Equality of partial readers on *every* token list. The evaluator can
return none. All early stops, both equality guards and the unused suffix
of each successful run are therefore covered by the same identity. -/
theorem controller_correct (tables : Tables) (g : Shape) (s : Statement) (r : Roster s)
    (hints : Bytes) (fit : Fits g) :
    controller g (tables.links s r hints) = link tables g s r hints := by
  simp only [controller,verify,verifyDot,link,bind_assoc,pure_bind,List.map_reverse,layer_formula]
  apply read_congr
  intro sel _ _ _
  apply read_congr
  intro col _ _ _
  apply read_congr
  intro rs es tail hr
  have hrlen := layer_length _ _ _ _ hr
  apply read_congr
  rintro ⟨constant,w⟩ _ _ _
  apply read_congr
  intro last es tail hl
  have hlast := many_length _ _ _ _ _ hl
  apply read_congr
  intro _ _ _ _
  apply read_congr
  intro q es tail hq
  exact points_correct g fit _ _ _ (by simp [hrlen]) hlast (many_length _ _ _ _ _ hq)

end
end FlatLink
