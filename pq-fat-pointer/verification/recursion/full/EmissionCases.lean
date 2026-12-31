import FullEmission
open Compact.Emission

private def w (n : UInt64) : Word := (n, n + 0x1234, n ^^^ 0x7f1f0000fedcba98)
private def a : Gate := (w 10, w 20)
private def b : Gate := (w 31, w 40)
private def c : Gate := (w 50, w 50)
private def d : Gate := (w (0-1), w 0x8000000000000002)
private def e : Gate := ((0,0,0), (0,0,0))
private def old : Store := ⟨fun _ => w 333, fun _ => 255⟩

-- Two dot ranges and an ordinary gate, in circuit publication order.
private def groups : List (List Gate) := [[a,b],[c,d],[e]]
private def mixed : List Ticket := [(c,2),(a,0),(d,3),(e,4),(b,1)]

example : Interleave (queues 0 groups) mixed := by
  apply Interleave.issue (before := [[(a,0),(b,1)]]) (after := [[(e,4)]]) (q := [(d,3)])
  apply Interleave.issue (before := []) (after := [[(d,3)],[(e,4)]]) (q := [(b,1)])
  apply Interleave.issue (before := [[(b,1)]]) (after := [[(e,4)]]) (q := [])
  apply Interleave.issue (before := [[(b,1)],[]]) (after := []) (q := [])
  apply Interleave.issue (before := []) (after := [[],[]]) (q := [])
  exact Interleave.done rfl

private def bothOdd : Layout := ⟨[4,0,3],[6,7,2]⟩

-- A fixed answer checks the limb choice and both padding copies independently.
private def oddCase :=
  (bothOdd.emit mixed old == ([w 50,w 10,w 40,w 40],[1,0,1,1])) &&
    (bothOdd.emit mixed old == bothOdd.gather groups.flatten)

private def destinations :=
  (List.range 10).map bothOdd.wire == [1,65535,6,2,0,65535,4,5,65535,65535]

private def compare (p : Layout) :=
  (p.emit mixed old == p.gather groups.flatten) &&
    (p.emit groups.flatten.zipIdx old == p.gather groups.flatten)

private def emptyCase :=
  compare ⟨[],[]⟩ && (Layout.emit ⟨[],[]⟩ [] old == ([],[]))

private def equalValues :=
  compare ⟨[4,5,8,9],[]⟩ && compare ⟨[],[4,5,8,9]⟩

private def oneOdd :=
  compare ⟨[5],[1,8]⟩ && compare ⟨[9,8],[5]⟩ && compare ⟨[],[1]⟩

-- These invalid cross-band picks would be rejected by Emission::compile.
-- They show why the disjointness precondition matters.
private def overlap :=
  let invalid : Layout := ⟨[4],[4]⟩
  invalid.emit mixed old != invalid.gather groups.flatten

#guard oddCase
#guard destinations
#guard emptyCase
#guard equalValues
#guard oneOdd
#guard overlap
#eval ("both odd, destinations, empty, equal values, one odd, overlap counterexample",
       [oddCase,destinations,emptyCase,equalValues,oneOdd,overlap])
