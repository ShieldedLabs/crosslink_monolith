module
import all TapeBufferReader
public import WhirDomain
public import WhirDecision

/-! First-order lowering of the two boxed callbacks in checked_host.rs.
    Store the scalar, the fold offset, and exactly the captured arguments
    of one of the two possible closure bodies. Every lookup checks its
    range and evaluates on precisely the suffix of the full point. -/
@[expose] public section
namespace Compact.Portable.WhirGlue
open Aeneas Aeneas.Std Result WP RustPilot alloc.vec ScalarBridge
open FlatProtocol FlatProtocol.Algebra WhirBatch WhirHost WhirArithmetic
open WhirFlow (Session)
set_option maxHeartbeats 1400000
set_option maxRecDepth 2100
noncomputable section

inductive Body where
  | ood (z : VectorE)
  | queries (n : Usize) (qs : Indices) (ws : VectorE)

def Body.width : Body → Nat
  | .ood z => z.val.length
  | .queries n _ _ => n.val

def Body.fits : Body → Prop
  | .ood _ => True
  | .queries n qs ws => n.val < 64 ∧ qs.val.length = ws.val.length

def Body.apply (xs : List E) : Body → E
  | .ood z => eqWords z.val xs
  | .queries n qs ws => induced n.val qs.val ws.val xs

structure Claim where
  factor : E
  start : Usize
  body : Body

def Claim.valid (n : Nat) (c : Claim) : Prop :=
  c.start.val + c.body.width = n ∧ c.body.fits

def Claim.evaluate (c : Claim) (xs : List E) : E := c.body.apply (xs.drop c.start.val)

def Claim.value (c : Claim) (xs : Point) : E := c.evaluate (xs.map ofScalar)

def Claim.pending (c : Claim) : Pending := (c.factor,c.value)

abbrev Table := Vec Claim
abbrev State := Session Table

def kept (n : Nat) (host : Table) (ds : List Pending) : Prop :=
  host.val.map Claim.pending = ds ∧ ∀ c ∈ host.val, c.valid n

def append (s : State) (c : Claim) : Result State := do
  let entries ← Vec.push s.host c
  ok {s with host := entries}

def count (s : State) : Result Usize := ok s.host.len

/-- Model the erased closure dispatch. The query branch calls the
    translated native induced_weight on the same point suffix. -/
def Claim.invoke (c : Claim) (xs : VectorE) : Result E :=
  match c.body with
  | .ood z => ok (eqWords z.val (xs.val.drop c.start.val))
  | .queries n qs ws => WhirDomain.applyQueries n qs ws xs c.start

theorem Claim.invoke_ok (c : Claim) (xs : VectorE) (fits : c.body.fits) :
    c.invoke xs = ok (c.evaluate xs.val) := by
  cases c with
  | mk scalar start body =>
    cases body with
    | ood _ => rfl
    | queries n qs ws => exact WhirDomain.application n fits.1 qs ws xs start

def lookup (s : State) (i : Usize) (xs : VectorE) : Result (E × E) := do
  let c ← s.host.index_usize i
  if c.start.val ≤ xs.val.length ∧ xs.val.length - c.start.val = c.body.width then
    let y ← c.invoke xs
    ok (c.factor,y)
  else fail .panic

variable {n : Nat} {s : State} {ds : List Pending} {xs : VectorE}

theorem count_ok (h : kept n s.host ds) : ∃ size, count s = ok size ∧ size.val = ds.length := by
  exact ⟨s.host.len,rfl,by rw [←h.1,List.length_map]; rfl⟩

theorem lookup_ok (h : kept n s.host ds) (good : ValidPoint n (point xs)) (i : Usize)
    (d : Pending) (get : ds[i.val]? = some d) :
    lookup s i xs = ok (entry (point xs) d) := by
  rw [←h.1,List.getElem?_map] at get
  obtain ⟨c,hc,rfl⟩ := Option.map_eq_some_iff.mp get
  obtain ⟨width,valid⟩ := h.2 c (List.mem_of_getElem? hc)
  have size : xs.val.length = n := by simpa [point] using good.1
  have fits : c.start.val ≤ xs.val.length ∧ xs.val.length - c.start.val = c.body.width := by omega
  obtain ⟨pos,eq⟩ := List.getElem?_eq_some_iff.mp hc
  obtain ⟨z,access,returned⟩ := TapeBufferReader.found (Vec.index_usize_spec s.host i pos)
  rw [returned,eq] at access
  simp only [lookup,access,bind_ok,ite_eq_left fits,c.invoke_ok xs valid,entry,Claim.pending,Claim.value,point,
    List.map_map,Function.comp_def,ofScalar_scalar,List.map_id_fun',id_eq]

theorem append_ok (h : kept n s.host ds) (space : ds.length < 12)
    (c : Claim) (valid : c.valid n) :
    ∃ u, append s c = ok u ∧ kept n u.host (ds ++ [c.pending]) ∧
      u.tape = s.tape ∧ u.folds = s.folds := by
  have room : s.host.val.length < Usize.max := by
    rw [←h.1,List.length_map] at space
    exact space.trans_le (by scalar_tac)
  obtain ⟨host,pushed,words⟩ := TapeBufferReader.found (Vec.push_spec s.host c room)
  refine ⟨{s with host},by simp [append,pushed],⟨?_,?_⟩,rfl,rfl⟩
  · simp [words,h.1]
  · intro x mem
    simp only [words,List.mem_append,List.mem_singleton] at mem
    rcases mem with earlier | rfl
    · exact h.2 _ earlier
    · exact valid

end
end Compact.Portable.WhirGlue
