module
import all TapeBufferReader
public import WhirDomain
public import WhirDecision
public import RustCheckedClaims.Funs

/-! Native records for the two checked weights. The generated storage,
    offset lookup and dispatch preserve each ordered claim and evaluate
    on precisely the required suffix of the full point. -/
@[expose] public section
namespace Compact.Portable.WhirGlue
open Aeneas Aeneas.Std Result WP RustPilot alloc.vec ScalarBridge
open FlatProtocol FlatProtocol.Algebra WhirBatch WhirHost WhirArithmetic
open WhirFlow (Session)
set_option maxHeartbeats 1400000
set_option maxRecDepth 2100
noncomputable section

abbrev Body := RustCheckedClaims.checked_claims.Body
abbrev Claim := RustCheckedClaims.checked_claims.Claim

def Body.width : Body → Nat
  | .Ood z => z.val.length
  | .Queries n _ _ => n.val

def Body.fits : Body → Prop
  | .Ood _ => True
  | .Queries n qs ws => n.val < 64 ∧ qs.val.length = ws.val.length

def Body.apply (xs : List E) : Body → E
  | .Ood z => eqWords z.val xs
  | .Queries n qs ws => induced n.val qs.val ws.val xs

def Claim.valid (n : Nat) (c : Claim) : Prop :=
  c.start.val + Body.width c.body = n ∧ Body.fits c.body

def Claim.evaluate (c : Claim) (xs : List E) : E := Body.apply (xs.drop c.start.val) c.body

def Claim.value (c : Claim) (xs : Point) : E := c.evaluate (xs.map ofScalar)

def Claim.pending (c : Claim) : Pending := (c.factor,c.value)

abbrev Table := Vec Claim
abbrev State := Session Table

def kept (n : Nat) (host : Table) (ds : List Pending) : Prop :=
  host.val.map Claim.pending = ds ∧ ∀ c ∈ host.val, c.valid n

def store (table : Table) (c : Claim) : Result Table :=
  match c.body with
  | .Ood z => RustCheckedClaims.checked_claims.push_ood table c.factor c.start z
  | .Queries n qs ws => RustCheckedClaims.checked_claims.push_queries table c.factor c.start n qs ws

theorem store_eq (table : Table) (c : Claim) : store table c = Vec.push table c := by
  cases c with
  | mk scalar start body => cases body <;> rfl

def append (s : State) (c : Claim) : Result State := do
  let entries ← store s.host c
  ok {s with host := entries}

def count (s : State) : Result Usize := RustCheckedClaims.checked_claims.count s.host.deref

def Claim.invoke (c : Claim) (xs : VectorE) : Result E :=
  RustCheckedClaims.checked_claims.invoke c xs.deref

theorem Claim.invoke_ok (c : Claim) (xs : VectorE) (fits : Body.fits c.body)
    (range : c.start.val ≤ xs.val.length ∧ xs.val.length - c.start.val = Body.width c.body) :
    c.invoke xs = ok (c.evaluate xs.val) := by
  have call := WhirVectors.suffix xs.deref c.start (by simpa [Vec.deref] using range.1)
  simp only [Claim.invoke,RustCheckedClaims.checked_claims.invoke,
    RustCheckedClaims.checked_vectors.suffix,call,bind_ok,Claim.evaluate]
  cases c with
  | mk scalar start body =>
    cases body with
    | Ood z =>
      dsimp only
      have shape : z.deref.val.length = (xs.deref.drop start).val.length := by
        simpa [Slice.getElem!_val_drop,Vec.deref,Body.width] using range.2.symm
      rw [RustCheckedClaims.checked_vectors.claim_eq,WhirVectors.claim_eq z.deref _ shape]
      simp [Slice.getElem!_val_drop,Vec.deref,Body.apply]
    | Queries n qs ws =>
      dsimp only
      let tail := xs.deref.drop start
      have run := WhirDomain.induced n fits.1 qs.deref
        (RustCheckedClaims.asDomain ws.deref) (RustCheckedClaims.asDomain tail)
        ws.val tail.val (by simp [RustCheckedClaims.asDomain,Vec.deref])
        (by simp [RustCheckedClaims.asDomain])
      rw [RustCheckedClaims.checked_domain.induced_weight,run,bind_ok]
      simp only [Body.apply,Vec.deref,Slice.from_val,tail,Slice.getElem!_val_drop]
      rfl

def lookup (s : State) (i : Usize) (xs : VectorE) : Result (E × E) :=
  RustCheckedClaims.checked_claims.weight s.host.deref i xs.deref

variable {n : Nat} {s : State} {ds : List Pending} {xs : VectorE}

theorem count_ok (h : kept n s.host ds) : ∃ size, count s = ok size ∧ size.val = ds.length := by
  exact ⟨s.host.deref.len,rfl,by
    rw [←h.1,List.length_map]
    change s.host.deref.val.length = _
    rw [Vec.deref,Slice.from_val]⟩

theorem lookup_ok (h : kept n s.host ds) (good : ValidPoint n (point xs)) (i : Usize)
    (d : Pending) (get : ds[i.val]? = some d) :
    lookup s i xs = ok (entry (point xs) d) := by
  rw [←h.1,List.getElem?_map] at get
  obtain ⟨c,hc,rfl⟩ := Option.map_eq_some_iff.mp get
  obtain ⟨width,valid⟩ := h.2 c (List.mem_of_getElem? hc)
  have size : xs.val.length = n := by simpa [point] using good.1
  have fits : c.start.val ≤ xs.val.length ∧ xs.val.length - c.start.val = Body.width c.body := by omega
  obtain ⟨pos,eq⟩ := List.getElem?_eq_some_iff.mp hc
  obtain ⟨z,access,returned⟩ := TapeBufferReader.found (Slice.index_usize_spec s.host.deref i
    (by simpa [Vec.deref] using pos))
  rw [returned] at access
  simp only [Vec.deref,Slice.from_val,eq] at access
  have invoke := Claim.invoke_ok c xs valid fits
  unfold Claim.invoke at invoke
  rw [lookup,RustCheckedClaims.checked_claims.weight,Vec.deref,access,bind_ok,invoke,bind_ok]
  simp only [entry,Claim.pending,Claim.value,point,List.map_map,Function.comp_def,
    ofScalar_scalar,List.map_id_fun',id_eq]

theorem append_ok (h : kept n s.host ds) (space : ds.length < 12)
    (c : Claim) (valid : c.valid n) :
    ∃ u, append s c = ok u ∧ kept n u.host (ds ++ [c.pending]) ∧
      u.tape = s.tape ∧ u.folds = s.folds := by
  have room : s.host.val.length < Usize.max := by
    rw [←h.1,List.length_map] at space
    exact space.trans_le (by scalar_tac)
  obtain ⟨host,pushed,words⟩ := TapeBufferReader.found (Vec.push_spec s.host c room)
  refine ⟨{s with host},by simp [append,store_eq,pushed],⟨?_,?_⟩,rfl,rfl⟩
  · simp [words,h.1]
  · intro x mem
    simp only [words,List.mem_append,List.mem_singleton] at mem
    rcases mem with earlier | rfl
    · exact h.2 _ earlier
    · exact valid

end
end Compact.Portable.WhirGlue
