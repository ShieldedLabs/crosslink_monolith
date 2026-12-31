module
public import FlatTranspose.Primitive
@[expose] public section
namespace FlatTranspose
open ScalarBridge FlatProtocol
noncomputable section

abbrev Rotation := Nat × Nat × Nat
abbrev Slots := Array Nat
abbrev LaneState := Array Algebra.Word × Array Algebra.Gate
abbrev AllState := Array Algebra.Word × LaneState
def rotPair : List Rotation := [(0,16,12),(1,8,7)]
def permutation : Slots := #[2,6,3,10,7,0,4,13,1,11,12,5,9,14,15,8]

def lane (arr : Array Nat) (m : Array Algebra.Word) (pass a : Nat) (z : LaneState)
    (r : Rotation) : LaneState :=
  let b := 4+(a+pass)%4
  let c := 8+(a+2*pass)%4
  let d := 12+(a+3*pass)%4
  let s := z.1
  let ab := Algebra.adder arr (s[a]?.getD #[]) (s[b]?.getD #[]) z.2
  let va := Algebra.adder arr ab.1 (m[8*pass+2*a+r.1]?.getD #[]) ab.2
  let vd := Algebra.mix (s[d]?.getD #[]) va.1 r.2.1
  let vc := Algebra.adder arr (s[c]?.getD #[]) vd va.2
  let vb := Algebra.mix (s[b]?.getD #[]) vc.1 r.2.2
  ((((s.setIfInBounds a va.1).setIfInBounds b vb).setIfInBounds c vc.1).setIfInBounds d vd,vc.2)

def round (arr : Array Nat) (z : AllState) (_ : Nat) : AllState :=
  let m := z.1
  (permutation.map (fun i => m[i]?.getD #[]),
   (List.range 2).foldl (fun q pass =>
    (List.range 4).foldl (fun z a => rotPair.foldl (fun t r => lane arr m pass a t r) z) q) z.2)

def raw (arr : Array Nat) (i : Nat) : Algebra.Word :=
  Array.ofFn fun j : Fin 32 => arr[32*i+j.val]?.getD 0

def seedState (arr : Array Nat) (active : Nat) : AllState :=
  (Array.ofFn (fun i : Fin 16 => raw arr (i.val+8)),
   Array.ofFn (fun i : Fin 16 =>
    if i.val<8 then raw arr i.val else if i.val≥12 then raw arr (i.val+12)
    else Array.ofFn (fun j : Fin 32 => if iv (i.val-8) j.val then active else 0)),#[])

def emitWord (arr : Array Nat) (s : Array Algebra.Word) (gs : Array Algebra.Gate) (i : Nat) :
    Array Algebra.Gate :=
  let ans := Algebra.mix (s[i]?.getD #[]) (s[i+8]?.getD #[]) 0
  (Algebra.mix ans (raw arr (28+i)) 0).foldl (fun q z => q.push (0,0,z)) gs

def eval (arr : Array Nat) (active : Nat) : Array Algebra.Gate :=
  let result := (List.range 7).foldl (fun z i => round arr z i) (seedState arr active)
  (List.range 8).foldl (fun g i => emitWord arr result.2.1 g i) result.2.2

structure Plan where
  s : Slots
  offset : Nat
  num : Nat
  rest : List Op
  ok : Bool

def sl (s : Slots) (i : Nat) := s[i]?.getD 0

def segment (s m : Slots) (off num pass a : Nat) (r : Rotation) : List Op :=
  let b := 4+(a+pass)%4
  let c := 8+(a+2*pass)%4
  let d := 12+(a+3*pass)%4
  [.add (sl s a) (sl s b) num,
   .add off (sl m (8*pass+2*a+r.1)) (num+1),
   .mix (sl s d) (off+1) r.2.1,
   .add (sl s c) (off+2) (num+2),
   .mix (sl s b) (off+3) r.2.2]

def advance (m : Slots) (pass a : Nat) (p : Plan) (r : Rotation) : Plan :=
  let b := 4+(a+pass)%4
  let c := 8+(a+2*pass)%4
  let d := 12+(a+3*pass)%4
  let n := p.offset
  let s := (((p.s.setIfInBounds a (n+1)).setIfInBounds b (n+4)).setIfInBounds c (n+3)).setIfInBounds d (n+2)
  let ok := p.ok && a < p.s.size && b < p.s.size && c < p.s.size && d < p.s.size &&
    8*pass+2*a+r.1 < m.size && p.num+2 < 336 &&
    decide (p.rest.take 5 = segment p.s m n p.num pass a r)
  ⟨s,n+5,p.num+3,p.rest.drop 5,ok⟩

def compileRound (z : Slots × Plan) (_ : Nat) : Slots × Plan :=
  let m := z.1
  (permutation.map (sl m),
   (List.range 2).foldl (fun q pass =>
    (List.range 4).foldl (fun w a => rotPair.foldl (advance m pass a) w) q) z.2)

def initial : Slots × Plan :=
  (#[8,9,10,11,12,13,14,15,16,17,18,19,20,21,22,23],
    ⟨#[0,1,2,3,4,5,6,7,372,373,374,375,24,25,26,27],376,0,tape,true⟩)

def completed := (List.range 7).foldl compileRound initial

end
end FlatTranspose
