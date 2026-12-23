module
public import Lookup.Single
public import Lookup.Refine
public import FlatTranspose.Scalar
@[expose] public section
namespace RustEval.Lookup
open FlatProtocol ScalarBridge FatPointer Wiring
open scoped FlatTranspose
noncomputable section

def make (f : Row → E) : Grid := Aeneas.Std.Array.from (List.ofFn f)
  (by simp only [List.length_ofFn]; rfl)

theorem read_make (f : Row → E) (i : Row) : get (make f) i = f i := by
  simp only [make,get,Aeneas.Std.Array.from_val,List.getElem_ofFn]

def rows (p : List E) (k : Nat) : Grid :=
  make (fun i => FlatTranspose.basis p (561*k+i.val))

def diag (r e : Grid) : Grid := make fun i => get r i * get e i

theorem read_row (p : List E) (k : Nat) (h : 561*(k+1) ≤ 2^p.length) (i : Row) :
    (Algebra.eqTable (p.map scalar))[561*k+i.val]? = some (scalar (get (rows p k) i)) := by
  have bound : 561*k+i.val < (weights p).length := by rw [weights_length]; omega
  rw [← Array.getElem?_toList,← FlatTranspose.table_scalar,List.getElem?_map,
    List.getElem?_eq_getElem bound,Option.map_some,rows,read_make]
  rw [weights_get]
  rfl

def columns (c : Col → E) : Algebra.Point := List.ofFn (fun b => scalar (c b))

theorem reads (p q : List E) (c : Col → E) (k : Nat)
    (hp : 561*(k+1) ≤ 2^p.length) (hq : 561*(k+1) ≤ 2^q.length) :
    Reads (Algebra.eqTable (p.map scalar)) (columns c) (Algebra.eqTable (q.map scalar))
      k (get (rows p k)) (get (rows q k)) c := by
  refine ⟨read_row p k hp,read_row q k hq,?_⟩
  intro j
  have hj : j.val < (columns c).length := by simp [columns,j.isLt]
  rw [List.getElem?_eq_getElem hj]
  simp only [columns,List.getElem_ofFn]

structure Piece where
  index : Nat
  sharedKey : Key
  commands : List Command

def plan (a : Piece) : Algebra.Plan × Nat :=
  (⟨561,(a.commands.foldl emit []).map assignment⟩,a.index)

def fits (p q : List E) (a : Piece) :=
  561*(a.index+1) ≤ 2^p.length ∧ 561*(a.index+1) ≤ 2^q.length

def execute (p q : List E) (a : Piece) :=
  let r := rows p a.index
  let e := rows q a.index
  run (initial r e (diag r e) a.sharedKey) a.commands

def combine (x y : Option Amount) : Option Amount := do
  let a ← x
  let b ← y
  return a+b

def merge (c : Col → E) (ts : List Evaluation) : Option Amount :=
  (ts.map (fun t => checked t c)).foldr combine (some 0)

def stepPlans (p q : List E) (c : Col → E) :=
  chunk (Algebra.eqTable (p.map scalar)) (columns c) (Algebra.eqTable (q.map scalar))

theorem pieces (p q : List E) (c : Col → E) (as' : List Piece)
    (h : ∀ a ∈ as', fits p q a) (s : Totals) :
    ∃ ts, List.Forall₂ (fun a t => execute p q a = Aeneas.Std.Result.ok t) as' ts ∧
      forIn (as'.map plan) s (stepPlans p q c) = (merge c ts).map (applyAmount s) := by
  induction as' generalizing s with
  | nil => exact ⟨[],.nil,by simp [merge,apply_zero]⟩
  | cons a as' ih =>
    obtain ⟨hp,hq⟩ := h a (by simp)
    obtain ⟨t,ht,eq⟩ := native_plan _ _ _ a.sharedKey a.commands s
      (fun i => read_make _ i) (reads p q c a.index hp hq)
    specialize ih (fun x hx => h x (by simp [hx]))
    change stepPlans p q c (plan a) s = (checked t c).map _ at eq
    rw [List.map_cons,List.forIn_cons,eq]
    cases et : checked t c with
    | none =>
      obtain ⟨ts,r,_⟩ := ih s
      exact ⟨t::ts,.cons ht r,by simp [merge,et,combine]⟩
    | some z =>
      obtain ⟨ts,r,e⟩ := ih (applyAmount s z)
      refine ⟨t::ts,.cons ht r,?_⟩
      have g : merge c (t::ts) = combine (some z) (merge c ts) := by simp [merge,et]
      rw [g]
      simp only [Option.map_some,Option.bind_eq_bind,Option.bind_some,e]
      cases merge c ts <;> simp [combine,apply_add]

def encode (x : Amount) : Nat × Values :=
  (scalar x.1,Vector.ofFn (fun b => scalar (x.2 b)))

theorem complete (s : FlatSpec.Statement) (r : FlatSpec.Roster s) (hs : FlatSpec.Bytes)
    (p q : List E) (c : Col → E) (ps : List Piece)
    (schedule : selected s r hs = ps.map plan)
    (h : ∀ a ∈ ps, fits p q a) :
    ∃ ts, List.Forall₂ (fun a t => execute p q a = Aeneas.Std.Result.ok t) ps ts ∧
      Algebra.linkMap s r hs (p.map scalar) (columns c) (q.map scalar) =
        (merge c ts).map encode := by
  obtain ⟨ts,h1,h2⟩ := pieces p q c ps h (Vector.replicate 18 0,0)
  refine ⟨ts,h1,?_⟩
  rw [← fold_exact,schedule,foldPlans]
  unfold stepPlans at h2
  rw [h2]
  cases merge c ts <;> simp [applyAmount,encode,Vector.get_eq_getElem]
end
end RustEval.Lookup
