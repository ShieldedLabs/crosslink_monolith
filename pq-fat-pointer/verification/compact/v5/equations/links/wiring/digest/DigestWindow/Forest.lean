module
public import DigestWindow.Tree
public import DigestWindow.Leaf
@[expose] public section
namespace DigestWindow
open Aeneas Aeneas.Std Result ScalarBridge RustEval FlatProtocol FlatSpec
open Compact.Portable RustPilot
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 500000

def load (x : Result U64) : NativePlan.Flow Nat := fun b => do
  let u ← x
  ok (u.val,b)

theorem load_ok (x : Result U64) (n : Nat) (h : ∃ u, x = ok u ∧ u.val = n) :
    load x = pure n := by
  obtain ⟨u,rfl,rfl⟩ := h
  funext b
  rw [load,bind_ok]
  rfl

def root (p : Path) (ht t : Nat) (roots : (List (Option Nat))) :
    NativePlan.Flow (ForInStep (List (Option Nat))) := do
  let ix ← load (leaf p (NativePlan.idx t))
  let at' ← NativePlan.call (5 <<< 54 ||| ht <<< 15 ||| t <<< 11 ||| ix) 16
  let r ← NativePlan.path at' ix (6 <<< 54 ||| ht <<< 19 ||| t <<< 15)
  return .yield (some r :: roots)

theorem root_ok (p : Path) (ht t : Nat) (h : t < 16) :
    root p ht t = NativePlan.root (packed p) ht t := by
  have hv := NativePlan.idx_eq t (by omega)
  have he := leaf_ok p (NativePlan.idx t) (by rw [hv];exact h)
  funext rs
  simp only [root,NativePlan.root,load_ok _ _ he,hv,pure_bind]

def forest (p : Path) (ht : Nat) : NativePlan.Flow (List (Option Nat)) :=
  forIn (List.range' 0 16) [] (root p ht)

theorem forest_ok (p : Path) (ht : Nat) :
    forest p ht = NativePlan.forest (packed p) ht := by
  have aux (t m : Nat) (h : t+m ≤ 16) (s : (List (Option Nat))) :
      forIn (List.range' t m) s (root p ht) =
        forIn (List.range' t m) s (NativePlan.root (packed p) ht) := by
    induction m generalizing t s with
    | zero => simp
    | succ m ih =>
      rw [List.range'_succ,List.forIn_cons,List.forIn_cons,root_ok p ht t (by omega)]
      congr 1
      funext v;cases v
      · rfl
      · exact ih _ (by omega) _
  exact aux 0 16 (by decide) []

def script (p : RustPaths.Path) : NativePlan.Flow Unit := do
  let pk := (WordDigits.recovered p).1
  let hints := (WordDigits.recovered p).2
  NativePlan.front (NativePlan.keyOf pk) pk hints
  let ht ← load (tree (path p))
  let roots ← forest (path p) ht
  let node ← NativePlan.crown ht roots
  let s ← forIn [8,8,14].zipIdx (node,ht) (WordDigits.ascent p)
  NativePlan.fixes s.1 14 2 (pk.drop 32)

theorem script_ok (p : RustPaths.Path) (h : WordDigits.Valid p) :
    script p = WordDigits.script p := by
  simp only [script,WordDigits.script,load_ok _ _ (tree_ok (path p)),forest_ok,
    packed_eq p h,pure_bind]
end
end DigestWindow
