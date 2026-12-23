module
public import FlatTranspose.NativeBase
public import RustActive.Prefix
public import Lookup.Parallel
@[expose] public section
namespace RustEval.Window
open Aeneas Aeneas.Std Result ScalarBridge FlatTranspose
noncomputable section

abbrev Four := Nat → E
def pack {T : Type} (cast : E → T) (x : Four) : Std.Array T 4#usize :=
  Std.Array.make 4#usize [cast (x 0), cast (x 1), cast (x 2), cast (x 3)]

structure Backend where
  product : E → E → Result E
  four : Four → Four → Result (List E)
  scalar_ok : ∀ a b, product a b = ok (a*b)
  four_ok : ∀ a b, four a b = ok [a 0*b 0,a 1*b 1,a 2*b 2,a 3*b 3]

def x86 : Backend where
  product a b := do
    let r ← RustXmm.mul (RustMixed.toX a) (RustMixed.toX b)
    ok (RustXmm.toE r)
  four a b := do
    let r ← RustYmm.field.gf2_64x3.mul4 (pack toY a) (pack toY b)
    ok (r.val.map RustYmm.toE)
  scalar_ok a b := by simp only [xmul,bind_ok]; rfl
  four_ok a b := by simp only [pack,RustYmm.mul4_correct,bind_ok,yresult]; rfl

def apple : Backend where
  product a b := do
    let r ← RustNeon.mul (toN a) (toN b)
    ok (RustNeon.toE r)
  four a b := do
    let r ← RustNeon.field.gf2_64x3.mul4 (pack toN a) (pack toN b)
    ok (r.val.map RustNeon.toE)
  scalar_ok a b := by simp only [nmul,bind_ok]; rfl
  four_ok a b := by simp only [pack,RustNeon.mul4_correct,bind_ok,nresult]; rfl

def tail (m : Backend) (x y : Four) (i : Nat) : Nat → Result (List E)
  | 0 => ok []
  | n+1 => do
    let z ← m.product (x i) (y i)
    let zs ← tail m x y (i+1) n
    ok (z::zs)

def chunks (m : Backend) (x y : Four) (i : Nat) : Nat → Result (List E)
  | n+4 => do
    let zs ← m.four (fun j => x (i+j)) (fun j => y (i+j))
    let rest ← chunks m x y (i+4) n
    ok (zs ++ rest)
  | n => tail m x y i n

theorem tail_eq (m : Backend) (x y : Four) (i n : Nat) :
    tail m x y i n = ok ((List.range' i n).map fun j => x j*y j) := by
  induction n generalizing i with
  | zero => rfl
  | succ n ih => simp only [tail,m.scalar_ok,bind_ok,ih,List.range'_succ,List.map_cons]

theorem chunks_eq (m : Backend) (x y : Four) (i n : Nat) :
    chunks m x y i n = ok ((List.range' i n).map fun j => x j*y j) := by
  match n with
  | 0 => exact tail_eq _ _ _ _ _
  | 1 => exact tail_eq _ _ _ _ _
  | 2 => exact tail_eq _ _ _ _ _
  | 3 => exact tail_eq _ _ _ _ _
  | n+4 =>
    rw [chunks,m.four_ok,bind_ok,chunks_eq m x y (i+4) n,bind_ok]
    rw [List.range'_succ,List.range'_succ,List.range'_succ,List.range'_succ]
    rfl
termination_by n

end
end RustEval.Window
