module
public import GkrMachine.Weighted
/-! The two-lane product in wiring_with pairs each gate coordinate
    with its reduction weight and beta in that order. -/
@[expose] public section
namespace RustGkrControl.Machine
open Aeneas Aeneas.Std Result ScalarBridge FlatTranspose
noncomputable section
set_option maxHeartbeats 1550000

def pair (cpu : Backend) (x y z : E) : Result (E × E) := do
  match cpu with
  | .x86 =>
    let a ← RustYmm.field.gf2_64x3.mul2 (Array.make 2#usize [toY x,toY x])
      (Array.make 2#usize [toY y,toY z])
    let lo ← Array.index_usize a 0#usize
    let hi ← Array.index_usize a 1#usize
    ok (RustYmm.toE lo,RustYmm.toE hi)
  | .apple =>
    let a ← RustNeon.field.gf2_64x3.mul2 (Array.make 2#usize [toN x,toN x])
      (Array.make 2#usize [toN y,toN z])
    let lo ← Array.index_usize a 0#usize
    let hi ← Array.index_usize a 1#usize
    ok (RustNeon.toE lo,RustNeon.toE hi)

theorem pair_ok (cpu : Backend) (x y z : E) : pair cpu x y z = ok (x*y,x*z) := by
  have fst {T : Type} (u v : T) :
      Array.index_usize (Array.make 2#usize [u,v]) 0#usize = ok u := rfl
  have snd {T : Type} (u v : T) :
      Array.index_usize (Array.make 2#usize [u,v]) 1#usize = ok v := rfl
  cases cpu <;> simp only [pair,ymm2,neon2,bind_ok,fst,snd] <;> rfl

def triples (cpu : Backend) (beta sq : E) : List E → List E → Result (List Triple)
  | [], _ | _, [] => ok []
  | x::xs, y::ys => do
    let (a,b) ← pair cpu x y beta
    let c ← multiply cpu a sq
    let rest ← triples cpu beta sq xs ys
    ok (⟨a,b,c⟩ :: rest)

theorem triples_ok (cpu : Backend) (beta : E) (xs ys : List E) :
    triples cpu beta (beta*beta) xs ys =
      ok (List.zipWith (Physical.triple beta) xs ys) := by
  induction xs generalizing ys with
  | nil => rfl
  | cons x xs ih =>
    cases ys with
    | nil => rfl
    | cons y ys =>
      rw [triples,pair_ok,bind_ok]
      simp only [uncurry_apply_pair,multiply_ok,bind_ok,ih,List.zipWith_cons_cons]
      rfl

end
end RustGkrControl.Machine
