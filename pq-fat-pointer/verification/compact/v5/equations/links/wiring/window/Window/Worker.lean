module
public import Window.Tile
@[expose] public section
namespace RustEval.Window
open Aeneas Aeneas.Std Result ScalarBridge FlatTranspose RustEval.Lookup
noncomputable section

def toGrid (xs : List E) := make (fun i => xs[i.val]?.getD zero)

theorem row_eq (p : List E) (k : Nat) (i : Row) :
    ((List.range' (561*k) 561).map (basis p))[i.val]?.getD zero = RustEval.get (rows p k) i := by
  have h : i.val < (List.range' (561*k) 561).length := by simp [i.isLt]
  rw [List.getElem?_map,List.getElem?_eq_getElem h,List.getElem_range',Option.map_some,
    Option.getD_some,rows,read_make]
  simp

theorem grid_eq (p : List E) (k : Nat) :
    toGrid ((List.range' (561*k) 561).map (basis p)) = rows p k := by
  unfold toGrid rows
  apply congrArg make
  funext i
  exact (row_eq p k i).trans (read_make _ i)

theorem grid_diag (p q : List E) (k : Nat) :
    let a := (List.range' (561*k) 561).map (basis p)
    let b := (List.range' (561*k) 561).map (basis q)
    toGrid ((List.range' 0 561).map (fun i => a[i]?.getD zero * b[i]?.getD zero)) =
      diag (rows p k) (rows q k) := by
  intro a b
  unfold diag toGrid
  apply congrArg make
  funext i
  have h : i.val < (List.range' 0 561).length := by simp [i.isLt]
  rw [List.getElem?_map,List.getElem?_eq_getElem h,List.getElem_range',Option.map_some,
    Option.getD_some,Nat.zero_add,Nat.one_mul]
  rw [show a[i.val]?.getD zero = _ from row_eq p k i,show b[i.val]?.getD zero = _ from row_eq q k i]

def worker (m : Backend) (p q : List E) (a : Piece) : Result Evaluation := do
  let rs ← window m p (561*a.index) 561
  let es ← window m q (561*a.index) 561
  let ds ← chunks m (fun i => rs[i]?.getD zero) (fun i => es[i]?.getD zero) 0 561
  run (initial (toGrid rs) (toGrid es) (toGrid ds) a.sharedKey) a.commands

theorem worker_ok (m : Backend) (p q : List E) (a : Piece)
    (hp : 10 ≤ p.length) (hq : 10 ≤ q.length) (h : fits p q a) :
    worker m p q a = execute p q a := by
  obtain ⟨h1,h2⟩ := h
  rw [worker,window_ok m p _ _ hp (by omega),bind_ok,window_ok m q _ _ hq (by omega),
    bind_ok,chunks_eq,bind_ok,grid_eq,grid_eq,grid_diag]
  rfl

theorem workers (m : Backend) (s : FlatSpec.Statement) (r : FlatSpec.Roster s)
    (hs : FlatSpec.Bytes) (p q : List E) (c : FatPointer.Wiring.Col → E) (ps : List Piece)
    (schedule : selected s r hs = ps.map plan)
    (hp : p.length = (FlatProtocol.shape s.signers.card).logCalls)
    (hq : q.length = (FlatProtocol.shape s.signers.card).logCalls) :
    ∃ ts, List.Forall₂ (fun a t => worker m p q a = ok t) ps ts ∧
      ∀ z, Reduced c ts z ↔
      FlatProtocol.Algebra.linkMap s r hs (p.map scalar) (columns c) (q.map scalar) = z.map encode := by
  obtain ⟨ts,ht,eq⟩ := parallel_correct s r hs p q c ps schedule hp hq
  have bound := fits_shape s r hs p q ps schedule hp hq
  refine ⟨ts,?_,eq⟩
  have pl : 10 ≤ p.length := hp.symm ▸ le_max_left ..
  have ql : 10 ≤ q.length := hq.symm ▸ le_max_left ..
  clear eq schedule
  induction ht with
  | nil => exact .nil
  | cons h _ ih =>
    exact .cons ((worker_ok m p q _ pl ql (bound _ (by simp))).trans h)
      (ih (fun x hx => bound x (by simp [hx])))
end
end RustEval.Window
