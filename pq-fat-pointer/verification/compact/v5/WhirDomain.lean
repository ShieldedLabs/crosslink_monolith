module
import all TapeBufferReader
public import WhirDomainColumn

/-! Exact native accumulation, including repeated queries and the shorter
    input convention of the shared zip. The output for each query is
    multiplied by that occurrence's own weight, starting with zero sum. -/
@[expose] public section
namespace Compact.Portable.WhirDomain
open Aeneas Aeneas.Std Result WP alloc.vec ScalarBridge WhirGlue RustCheckedDomain
set_option maxHeartbeats 1700000
set_option maxRecDepth 2400
noncomputable section

theorem sum (queries : Slice U64) (weights pt : Slice field.E) (rows : Rows)
    (n : Nat) (acc : E) (i : Usize) (qs : List U64) (ws zs : List E)
    (hr : rows.val = cells (n+1)) (hz : pt.val = zs.map pack)
    (hq : queries.val.drop i.val = qs) (hw : weights.val.drop i.val = ws.map pack) :
    checked_domain.induced_weight_loop queries weights pt rows (pack acc) i =
      ok (pack ((List.zipWith (weighted n zs) ws qs).foldl plus acc)) := by
  induction qs generalizing acc i ws with
  | nil =>
    rw [checked_domain.induced_weight_loop,ite_eq_right (at_end queries i hq)]
    simp
  | cons q qs ih =>
    obtain ⟨more,read,after⟩ := at_next queries i hq
    rw [checked_domain.induced_weight_loop,ite_eq_left more]
    cases ws with
    | nil =>
      rw [ite_eq_right (at_end weights i hw)]
      simp
    | cons w ws =>
      rw [List.map_cons] at hw
      obtain ⟨available,here,rest⟩ := at_next weights i hw
      obtain ⟨j,inc,hj⟩ := TapeBufferReader.found
        (Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac))
      change j.val = i.val + 1 at hj
      rw [← hj] at rest after
      rw [ite_eq_left available]
      simp only [here,read,column n rows pt q w zs hr hz,e_add,inc,bind_ok,
        List.zipWith_cons_cons,List.foldl_cons]
      exact ih _ j ws after rest

theorem induced (mu : Usize) (small : mu.val < 64) (queries : Slice U64)
    (weights pt : Slice field.E) (ws zs : List E)
    (hw : weights.val = ws.map pack) (hz : pt.val = zs.map pack) :
    checked_domain.induced_weight mu queries weights pt =
      ok (pack (WhirGlue.induced mu.val queries.val ws zs)) := by
  obtain ⟨rows,call,hr⟩ := normalizers mu small
  simp only [checked_domain.induced_weight,call,e_zero,bind_ok]
  exact sum queries weights pt rows mu.val zero 0#usize queries.val ws zs hr hz
    (by simp) (by simpa using hw)

/-- Reinterpret the same vector's suffix in the domain extraction. -/
def suffix (xs : Vec E) (start : Usize) : Slice field.E :=
  (Vec.from ((xs.val.drop start.val).map pack) (by
    rw [List.length_map,List.length_drop]
    exact (Nat.sub_le _ _).trans xs.property)).deref

theorem suffix_eq (xs : Vec E) (start : Usize) :
    (suffix xs start).val = (xs.val.drop start.val).map pack := by
  simp only [suffix,Vec.deref,Slice.from_val,Vec.from_val]

def applyQueries (mu : Usize) (qs : Vec U64) (ws xs : Vec E) (start : Usize) :
    Result E := do
  let y ← checked_domain.induced_weight mu qs.deref (suffix ws 0#usize) (suffix xs start)
  ok (unpack y)

theorem application (mu : Usize) (small : mu.val < 64)
    (qs : Vec U64) (ws xs : Vec E) (start : Usize) :
    applyQueries mu qs ws xs start =
      ok (WhirGlue.induced mu.val qs.val ws.val (xs.val.drop start.val)) := by
  have call := induced mu small qs.deref (suffix ws 0#usize) (suffix xs start)
    ws.val (xs.val.drop start.val) (by simp [suffix_eq]) (suffix_eq xs start)
  rw [applyQueries,call,bind_ok,Vec.deref,Slice.from_val]
  rfl

end
end Compact.Portable.WhirDomain
