module
import all Aeneas.Std.Core.Cmp
import all TapeBufferReader
import all WhirPowers
public import WhirExpected

/-! Final query decision including early rejection at any occurrence.
    The host's paired traversal sees equal lengths by the exact query
    and opened-row representations, even with duplicate sampled indices. -/
@[expose] public section
namespace Compact.Portable.WhirFold
open Aeneas Aeneas.Std Result WP alloc.vec ScalarBridge RustCheckedFold
open FlatSpec FlatProtocol FlatProtocol.Algebra WhirReads WhirBatch
set_option maxHeartbeats 2050000
set_option maxRecDepth 2300

theorem mismatch (a b : E) :
    core.cmp.PartialEq.ne.trait_default field.E.Insts.CoreCmpPartialEqE a b =
      ok (!(scalar a == scalar b)) := by
  have repr : (a.c0 == b.c0 && a.c1 == b.c1 && a.c2 == b.c2) = (scalar a == scalar b) := by
    rw [Bool.eq_iff_iff]
    simp only [Bool.and_eq_true,beq_iff_eq]
    constructor
    · obtain ⟨_,_,_⟩ := a
      obtain ⟨_,_,_⟩ := b
      rintro ⟨⟨eq1,eq2⟩,eq3⟩
      simp only at eq1 eq2 eq3
      rw [eq1,eq2,eq3]
    · intro eq
      rw [scalar_inj _ _ eq]
      exact ⟨⟨rfl,rfl⟩,rfl⟩
  simp only [core.cmp.PartialEq.ne.trait_default,core.cmp.PartialEq.ne.default,
    field.E.Insts.CoreCmpPartialEqE.eq,repr]
  cases scalar a == scalar b <;> simp

variable {g : Shape} {v : FlatProtocol.Level}

private theorem compare_loop (law : RowLaw (adapter Unit) g) (level : v ∈ levels g)
    (alphas : VectorE) (folds : (point alphas).length = v.folds)
    (xs : Slice E) (ns : Vec (E × E)) (small : ns.val.length ≤ 5)
    (size : xs.val.length = 2^ns.val.length) (isNorm : normView ns.val = normalizers v.remaining)
    (qs : Slice U64) (ys : Slice (Vec U64)) (i : Usize)
    (js : List U64) (ws : List (Vec U64)) (raw : List Bytes)
    (left : qs.val.drop i.val = js) (right : ys.val.drop i.val = ws)
    (cells : List.Forall₂ (Cell v) ws raw) (same : raw.length = js.length) :
    checked_fold.check_rows_loop (v.folds == 6) xs alphas.deref qs ys ns i =
      ok (raw.map (fun b => mle (Algebra.lanes v b) (point alphas)) ==
        js.map (fun j => Algebra.evaluate (xs.val.map scalar) (normalizers v.remaining) j.val)) := by
  induction cells generalizing i js with
  | nil =>
    have len := congrArg List.length left
    rw [List.length_drop,←same,List.length_nil] at len
    have done : ¬ i < qs.len := by scalar_tac
    have none : js = [] := List.eq_nil_of_length_eq_zero same.symm
    rw [checked_fold.check_rows_loop,ite_eq_right done,none]
    rfl
  | @cons w b ws bs cell _ ih =>
    cases js with
    | nil => simp at same
    | cons j js =>
      obtain ⟨steps,ask,rem⟩ := WhirPowers.element qs i _ _ left
      obtain ⟨go,read,tail⟩ := WhirPowers.element ys i _ _ right
      obtain ⟨x,call,opened⟩ := law v level alphas folds w b cell
      change checked_fold.folded (v.folds == 6) w.deref alphas.deref = ok x at call
      obtain ⟨y,compute,correct⟩ := TapeBufferReader.found (expected xs ns.deref j
        (by simpa only [Vec.deref,Slice.from_val] using small)
        (by simpa only [Vec.deref,Slice.from_val] using size))
      simp only [Vec.deref,Slice.from_val,isNorm] at correct
      rw [checked_fold.check_rows_loop,ite_eq_left steps,ite_eq_left go]
      simp only [ask,read,call,compute,bind_ok,mismatch,opened,correct,List.map_cons,List.cons_beq_cons]
      cases eq : mle (Algebra.lanes v b) (point alphas) ==
          Algebra.evaluate (xs.val.map scalar) (normalizers v.remaining) j.val with
      | false => rfl
      | true =>
        obtain ⟨k,inc,hk⟩ := TapeBufferReader.found
          (Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac))
        change k.val = i.val + 1 at hk
        have result := ih k js (by rw [hk,rem]) (by rw [hk,tail]) (by simpa using same)
        simp [inc,result]

theorem check (law : RowLaw (adapter Unit) g) (level : v ∈ levels g)
    (mu : Usize) (depth : mu.val = v.remaining) (small : mu.val ≤ 5)
    (xs alphas : VectorE) (folds : (point alphas).length = v.folds)
    (qs : Indices) (ys : Rows) (a : Close)
    (residual : point xs = a.residual) (width : (point xs).length = 2^v.remaining)
    (positions : indices qs = a.q.indices) (ordered : Opened v ys a.q) :
    checked_fold.check_rows (v.folds == 6) mu xs.deref alphas.deref qs.deref ys.deref =
      ok (matchesRows a v (point alphas)) := by
  obtain ⟨ns,run,len,eq⟩ := TapeBufferReader.found (norms mu small)
  obtain ⟨same,cells⟩ := ordered
  have size : xs.deref.val.length = 2^ns.val.length := by
    simpa only [point,List.length_map,Vec.deref,Slice.from_val,len,depth] using width
  have step := compare_loop law level alphas folds xs.deref ns (by omega) size
    (by rw [eq,depth]) qs.deref ys.deref 0#usize qs.val ys.val a.q.rows
    (by simp [Vec.deref]) (by simp [Vec.deref]) cells (by rw [same,←positions];simp [indices])
  simp only [point] at residual
  simp only [indices] at positions
  simpa only [checked_fold.check_rows,run,bind_ok,matchesRows,answers,Vec.deref,Slice.from_val,
    ←positions,←residual,List.map_map,Function.comp_def] using step

end Compact.Portable.WhirFold
