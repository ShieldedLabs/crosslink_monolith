module
import all TapeBufferReader
public import ReaderLevel
public import GeometryKernel

/-!
Build the ordered WHIR level plan using the translated arithmetic on
machine words. The count list still comes from the independent Lean
specification. Keeping the packed tuple lets the phase controller consume
the exact result, including the padded width and the final-round flag.
-/
@[expose] public section
namespace Compact.Portable.LevelPlan
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP
open FlatProtocol
set_option maxHeartbeats 800000

structure Entry where
  count : Usize
  data : RustLevel.Schedule

def Entry.view (e : Entry) : FlatProtocol.Level × Nat :=
  ReaderLevel.unpack e.count.val e.data

/-- Conversion failures and a rejected arithmetic input are unreachable for
    every supported shape. A malformed proof may still fail during replay. -/
def one (g : Shape) (length : Nat) (arg : Nat × Nat) : Result Entry := do
  if h : fitsWord g.mu ∧ fitsWord g.lanes ∧ fitsWord arg.2 ∧
      fitsWord length ∧ fitsWord arg.1 then
    let n := machine arg.1 h.2.2.2.2
    let value ← RustLevel.schedule (machine g.mu h.1) (machine g.lanes h.2.1)
      (machine arg.2 h.2.2.1) (machine length h.2.2.2.1) n
    match value with
    | none => fail .panic
    | some data => ok ⟨n,data⟩
  else fail .panic

def expected (g : Shape) (a : Nat × Nat) : FlatProtocol.Level × Nat :=
  let r := g.mu - (6 + 4*a.2)
  (⟨if a.2 = 0 then 6 else 4, r, r + (1 + 3*a.2), a.1,
    if a.2 = 0 then g.lanes else 48, a.2 + 1 == (queries g.mu).length⟩,
    if a.2 = 0 then 64 else 48)

theorem one_exact (g : Shape)
    (range : 18 ≤ g.mu ∧ g.mu ≤ 30) (width : 1 ≤ g.lanes ∧ g.lanes ≤ 64)
    (a : Nat × Nat) (ha : a ∈ (queries g.mu).zipIdx) :
    ∃ e, one g (queries g.mu).length a = ok e ∧ e.view = expected g a := by
  have hq := List.mem_zipIdx_iff_getElem?.mp ha
  obtain ⟨len,counts⟩ := ReaderLevel.query_bounds _ range
  have size := counts a.1 (List.mem_of_getElem? hq)
  have hi := (List.getElem?_eq_some_iff.mp hq).1
  have bound : 226 ≤ Usize.max := by scalar_tac
  have fits : fitsWord g.mu ∧ fitsWord g.lanes ∧ fitsWord a.2 ∧
      fitsWord (queries g.mu).length ∧ fitsWord a.1 := by unfold fitsWord; omega
  unfold one
  rw [dite_eq_left fits]
  obtain ⟨out,eq,v,hv,h⟩ := TapeBufferReader.found (ReaderLevel.schedule_indexed
    (machine g.mu fits.1) (machine g.lanes fits.2.1) (machine a.2 fits.2.2.1)
    (machine (queries g.mu).length fits.2.2.2.1) (machine a.1 fits.2.2.2.2)
    g rfl rfl range width rfl hq)
  simp only [machine_val,levels,List.getElem?_map,List.getElem?_zipIdx,hq,
    Option.map_some,Nat.zero_add,Option.some.injEq] at hv
  subst v
  cases out with
  | none => contradiction
  | some data =>
    simp only [eq,bind_ok,Result.ok.injEq,exists_eq_left']
    exact Option.some.inj h

def build (g : Shape) (qs : List Nat) : Result (List Entry) :=
  qs.zipIdx.mapM (one g qs.length)

theorem build_exact (g : Shape)
    (range : 18 ≤ g.mu ∧ g.mu ≤ 30) (width : 1 ≤ g.lanes ∧ g.lanes ≤ 64) :
    ∃ entries, build g (queries g.mu) = ok entries ∧
      entries.map Entry.view = (queries g.mu).zipIdx.map (expected g) := by
  suffices ∀ xs : List (Nat × Nat), (∀ a ∈ xs, a ∈ (queries g.mu).zipIdx) →
      ∃ entries, xs.mapM (one g (queries g.mu).length) = ok entries ∧
        entries.map Entry.view = xs.map (expected g) from
    this _ (fun _ h => h)
  intro xs
  induction xs with
  | nil => exact fun _ => ⟨[], rfl, rfl⟩
  | cons a xs ih =>
    intro ha
    obtain ⟨e,h1,h2⟩ := one_exact g range width a (ha a (by simp))
    obtain ⟨es,h3,h4⟩ := ih (fun b h => ha b (List.mem_cons_of_mem _ h))
    refine ⟨e :: es,?_,by rw [List.map_cons,List.map_cons,h2,h4]⟩
    rw [List.mapM_cons,h1,h3]
    simp only [bind_tc_eq,bind_ok,pure_tc_eq]

theorem ordered (g : Shape) (es : List Entry)
    (h : es.map Entry.view = (queries g.mu).zipIdx.map (expected g)) :
    es.map (fun e => e.view.1) = levels g := by
  simpa only [List.map_map,Function.comp_def,levels,expected] using congrArg (List.map Prod.fst) h

theorem indexed (g : Shape) (es : List Entry)
    (h : es.map Entry.view = (queries g.mu).zipIdx.map (expected g))
    (i : Nat) (e : Entry) (he : es[i]? = some e) :
    ∃ v, (levels g)[i]? = some v ∧ e.view = (v, if i = 0 then 64 else 48) := by
  have first := ordered g es h
  rw [← first,List.getElem?_map,he,Option.map_some]
  have atIndex := congrArg (fun xs => xs[i]?) h
  simp only [List.getElem?_map,List.getElem?_zipIdx,Nat.zero_add,he,
    Option.map_some] at atIndex
  cases hq : (queries g.mu)[i]? with
  | none => simp [hq] at atIndex
  | some n =>
    rw [hq,Option.map_some,Option.map_some,Option.some.injEq] at atIndex
    exact ⟨e.view.1,rfl,by rw [atIndex]; rfl⟩

theorem signer (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024) :
    ∃ es, build (shape k) (queries (shape k).mu) = ok es ∧
      es.map (fun e => e.view.1) = levels (shape k) ∧
      ∀ i e, es[i]? = some e →
        ∃ v, (levels (shape k))[i]? = some v ∧ e.view = (v, if i = 0 then 64 else 48) := by
  obtain ⟨r,w⟩ := ReaderLevel.signer_bounds k lo hi
  obtain ⟨es,h,eq⟩ := build_exact _ r w
  exact ⟨es,h,ordered _ es eq,indexed _ es eq⟩

end Compact.Portable.LevelPlan
