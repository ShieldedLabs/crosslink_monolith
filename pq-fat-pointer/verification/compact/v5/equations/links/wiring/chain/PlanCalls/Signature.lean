module
public import PlanCost.Quad
@[expose] public section
namespace PlanCost
open FlatProtocol FlatProtocol.Algebra FlatSpec

def fors (key : Bytes) (packed ht t : Nat) (roots : Nodes) :
    Build (ForInStep Nodes) := do
  let idx := packed >>> (11*t) % 2048
  let leaf ← call key (5*2^54 + ht*2^15 + t*2^11 + idx) 16
  let r ← path key leaf idx (6*2^54 + ht*2^19 + t*2^15) 11 11
  return .yield (some r :: roots)

def step (key : Bytes) (base c j : Nat) (prev : Option Nat) :
    Build (ForInStep (Option Nat)) := do
  let i ← call key (base + c*4 + j) 16
  if let some k := prev then copy i 4 2 k
  return .yield (some i)

def chain (key : Bytes) (base : Nat) (x : Nat × Nat) (heads : Nodes) :
    Build (ForInStep Nodes) :=
  match x with
  | (d,c) => do
    let prev ← forIn [4-d:4] none (step key base c)
    return .yield (prev :: heads)

def layer (key hints : Bytes) (x : Nat × Nat) (s : Nat × Nat) :
    Build (ForInStep (Nat × Nat)) :=
  match x with
  | (height,l) => do
    let data := (hints.drop (32+16*l)).take 16
    Algebra.fix s.1 14 2 data
    let leaf := s.2 % 2^height
    let tree := s.2 >>> height
    let heads ← forIn (FatPointer.Wots.digits (FlatProtocol.low 16 data)).zipIdx []
      (chain key (9*2^54+l*2^44+tree*2^22+leaf*256))
    let node ← quad key heads.reverse (10*2^54+l*2^42+tree*2^20+leaf*64) 4 3
    let node ← path key node leaf (11*2^54+l*2^40+tree*2^18) 14 height
    return .yield (node,tree)

theorem signature_eq (id pk hints : Bytes) : signature id pk hints = (do
    let msg ← call id 0 48
    Algebra.fix msg 4 6 pk
    let salt ← call pk (2^54) 32
    let inner ← call pk 0 32
    copy inner 0 4 salt
    copy inner 4 4 msg
    let digest ← call pk (2*2^54) 32
    copy digest 4 4 inner
    Algebra.fix digest 14 4 hints
    let packed := FlatProtocol.low 32 hints
    let ht := packed >>> 176 % 2^30
    let roots ← forIn [:16] [] (fors pk packed ht)
    let node ← quad pk roots.reverse (7*2^54+ht*16) 2 2
    let s ← forIn [8,8,14].zipIdx (node,ht) (layer pk hints)
    Algebra.fix s.1 14 2 (pk.drop 32)) := by
  rfl
end PlanCost
