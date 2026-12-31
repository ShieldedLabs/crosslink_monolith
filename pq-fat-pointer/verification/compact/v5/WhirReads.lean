module
import all Init.Control.State
import all Init.Control.Option
public import FlatProtocol

/-! Replay of the independent equations on a completed structural pass.
    Structural reads describe the event order only. Neither arithmetic guard
    appears in the structural premises. -/
@[expose] public section
namespace Compact.Portable.WhirReads
open FlatSpec FlatProtocol FlatProtocol.Algebra
set_option maxHeartbeats 1300000
set_option maxRecDepth 1850
local infixl:70 " ⊗ " => Algebra.mul

def run (vs : List FlatProtocol.Level) (target : Scalar)
    (before : Point) (deferred : List Weight) (basis : Weight) : Read Unit := do
  let mut claim := target
  let mut point := before
  let mut glue := deferred
  for v in vs do
    let norm := normalizers v.remaining
    let rs ← layer v.folds
    let p := rs.map Round.t
    claim := fold rs claim
    point := point ++ p
    if v.final then
      let residual ← many (2^v.remaining) value
      let (qs,answers,_) ← queriesAt v p
      guard (answers == qs.map (evaluate residual norm))
      let tail ← layer v.remaining
      let x := tail.map Round.t
      let full := point ++ x
      let weight := basis (full.drop 6 ++ full.take 6) ^^^ sum (glue.map (· full))
      guard (fold tail claim == (weight ⊗ mle residual x))
      return
    root
    let z ← many v.remaining sample
    let ood ← value
    let (qs,answers,t) ← queriesAt v p
    claim := claim ^^^ (t ⊗ (ood ^^^ (t ⊗ poly answers t)))
    let start := point.length
    let extra := fun (full : Point) =>
      let x := full.drop start
      t ⊗ (eq z x ^^^ (t ⊗ poly (qs.map (column norm · x)) t))
    glue := extra :: glue
  failure

theorem start (g : Shape) (target : Scalar) (basis : Weight) :
    run (levels g) target [] [] basis = Algebra.whir g target basis := rfl

/-- All challenge events consumed for the sampled indices, the optional
    nonfinal mixing scalar and the opening in the sampled order. -/
structure Query where
  nonce : Nat
  draws : Point
  mix : Scalar
  indices : List Nat
  rows : List Bytes

def Query.suffix (q : Query) (v : FlatProtocol.Level) (rest : List Event) : List Event :=
  let ending := Event.opening v q.indices q.rows :: rest
  if v.final then ending else .challenge q.mix :: ending

structure Query.Reads (q : Query) (v : FlatProtocol.Level) (es rest : List Event) : Prop where
  draws : (many ((v.count + 192/v.depth - 1)/(192/v.depth)) sample).run es =
    some (q.draws, q.suffix v rest)
  same : q.indices.length = v.count
  matched : q.rows.length = q.indices.length

theorem Query.reads (q : Query) (v : FlatProtocol.Level) (p : Point)
    (events rest : List Event) (h : q.Reads v events rest) :
    (queriesAt v p).run (.nonce q.nonce :: events) =
      some ((q.indices,q.rows.map (fun row => mle (Algebra.lanes v row) p),
        if v.final then 0 else q.mix),rest) := by
  have hx := h.draws
  have skip : (discard (many ((v.count + 192/v.depth - 1)/(192/v.depth)) Algebra.sample)).run events = some (PUnit.unit,q.suffix v rest) := by
    change ((fun _ => PUnit.unit) <$> (many ((v.count + 192/v.depth - 1)/(192/v.depth)) Algebra.sample)).run events = _
    simp [hx]
  cases f : v.final <;>
    simp [queriesAt,pop,skip,Query.suffix,f]
  rfl

/-- This is the complete nonterminal read set. The Merkle and sampling
    obligations are parameterized separately at the host interface. -/
structure Advance where
  next : Bytes
  z : Point
  value : Scalar
  q : Query
  post : List Event
  draws : List Event

structure Advance.Reads (a : Advance) (v : FlatProtocol.Level) (es rest : List Event) : Prop where
  root : es = .digest a.next :: a.post
  samples : (many v.remaining sample).run a.post =
    some (a.z, .value a.value :: .nonce a.q.nonce :: a.draws)
  query : a.q.Reads v a.draws rest

structure Close where
  residual : Point
  q : Query
  draws : List Event
  last : List Event
  tail : List Round

structure Close.Reads (a : Close) (v : FlatProtocol.Level) (es : List Event) : Prop where
  values : (many (2^v.remaining) value).run es = some (a.residual, .nonce a.q.nonce :: a.draws)
  query : a.q.Reads v a.draws a.last
  tail : (layer v.remaining).run a.last = some (a.tail, [])

def answers (q : Query) (v : FlatProtocol.Level) (p : Point) :=
  q.rows.map (fun row => mle (Algebra.lanes v row) p)

def added (a : Advance) (v : FlatProtocol.Level) (start : Nat) : Weight := fun full =>
  let x := full.drop start
  a.q.mix ⊗ (Algebra.eq a.z x ^^^ (a.q.mix ⊗
    poly (a.q.indices.map (column (normalizers v.remaining) · x)) a.q.mix))

def raised (a : Advance) (v : FlatProtocol.Level) (p : Point) (folded : Scalar) :=
  folded ^^^ (a.q.mix ⊗ (a.value ^^^ (a.q.mix ⊗ poly (answers a.q v p) a.q.mix)))

def matchesRows (a : Close) (v : FlatProtocol.Level) (p : Point) :=
  answers a.q v p == a.q.indices.map (evaluate a.residual (normalizers v.remaining))

def terminal (a : Close) (point : Point) (glue : List Weight)
    (basis : Weight) (claim : Scalar) :=
  let tail := a.tail.map Round.t
  let full := point ++ tail
  let weight := basis (full.drop 6 ++ full.take 6) ^^^ Algebra.sum (glue.map (· full))
  fold a.tail claim == (weight ⊗ mle a.residual tail)

theorem next (v : FlatProtocol.Level) (vs : List FlatProtocol.Level)
    (target : Scalar) (point : Point) (glue : List Weight) (basis : Weight)
    (events post rest : List Event) (rounds : List Round) (a : Advance)
    (nonfinal : v.final = false)
    (rs : (layer v.folds).run events = some (rounds,post))
    (h : a.Reads v post rest) :
    (run (v::vs) target point glue basis).run events =
      (run vs (raised a v (rounds.map Round.t) (fold rounds target))
        (point ++ rounds.map Round.t)
        (added a v (point ++ rounds.map Round.t).length :: glue) basis).run rest := by
  have q := a.q.reads v (rounds.map Round.t) a.draws rest h.query
  simp only [nonfinal,Bool.false_eq_true,ite_false] at q
  simp [run, List.forIn_cons,rs,nonfinal,h.root,Algebra.root,pop,h.samples,value,q,
    raised,answers]
  rfl

theorem last (v : FlatProtocol.Level) (vs : List FlatProtocol.Level)
    (target : Scalar) (point : Point) (glue : List Weight) (basis : Weight)
    (events post : List Event) (rounds : List Round) (a : Close)
    (final : v.final = true)
    (rs : (layer v.folds).run events = some (rounds,post)) (h : a.Reads v post) :
    (run (v::vs) target point glue basis).run events =
      if matchesRows a v (rounds.map Round.t) &&
        terminal a (point ++ rounds.map Round.t) glue basis (fold rounds target)
      then some ((),[]) else none := by
  have q := a.q.reads v (rounds.map Round.t) a.draws a.last h.query
  simp only [final,ite_true] at q
  simp [run,List.forIn_cons,rs,final,h.values,q,matchesRows,terminal,answers,guard]
  split
  · rename_i valid
    simp [valid,h.tail]
    split <;> rfl
  · rename_i bad
    simp only [bad,false_and,ite_false]
    rfl

end Compact.Portable.WhirReads
