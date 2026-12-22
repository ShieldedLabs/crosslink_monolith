module
import all TapeBufferReader
public import WhirDomainRows
public import WhirColumns

/-! The fused subspace evaluation agrees with the corresponding list zip.
    In particular the last, unused normalizer need not be evaluated and
    a short input always stops the loop at the shorter length. -/
@[expose] public section
namespace Compact.Portable.WhirDomain
open Aeneas Aeneas.Std Result WP alloc.vec ScalarBridge WhirGlue RustCheckedDomain
set_option maxHeartbeats 1700000
set_option maxRecDepth 2400
noncomputable section

theorem at_end {A : Type} (s : Slice A) (i : Usize) (done : s.val.drop i.val = []) :
    ¬ i < s.len := by
  have len := congrArg List.length done
  rw [List.length_drop,List.length_nil] at len
  change ¬ i.val < s.val.length
  omega

theorem at_next {A : Type} (s : Slice A) (i : Usize) {a : A} {ys : List A}
    (seen : s.val.drop i.val = a::ys) :
    i < s.len ∧ s.index_usize i = ok a ∧ s.val.drop (i.val+1) = ys := by
  have len := congrArg List.length seen
  rw [List.length_drop,List.length_cons] at len
  have pos : i.val < s.val.length := by omega
  rw [List.drop_eq_getElem_cons pos] at seen
  obtain ⟨x,idx,hx⟩ := TapeBufferReader.found (Slice.index_usize_spec s i pos)
  obtain ⟨eq,tail⟩ := List.cons.inj seen
  exact ⟨pos,by rw [idx,hx,eq],tail⟩

def terms (zs : List E) (rs : List U64) (x : U64) :=
  List.zipWith (fun a b => plus one (times a (WhirGlue.word (1#u64 ^^^ b)))) zs (coordinates rs x)

theorem walk (rows : Slice Row) (pt : Slice field.E) (acc : E) (x : U64)
    (i : Usize) (rs : List U64) (zs : List E)
    (hr : rows.val.drop i.val = rs.map cell)
    (hz : pt.val.drop i.val = zs.map pack) :
    checked_domain.column_loop rows (pack acc) pt x i =
      ok (pack ((terms zs rs x).foldl times acc)) := by
  induction zs generalizing acc x i rs with
  | nil =>
    rw [checked_domain.column_loop,ite_eq_right (at_end pt i hz)]
    simp [terms]
  | cons a zs ih =>
    rw [List.map_cons] at hz
    obtain ⟨more,read,after⟩ := at_next pt i hz
    rw [checked_domain.column_loop,ite_eq_left more]
    cases rs with
    | nil =>
      rw [ite_eq_right (at_end rows i hr)]
      simp [terms,coordinates]
    | cons r rs =>
      rw [List.map_cons] at hr
      obtain ⟨available,here,rest⟩ := at_next rows i hr
      obtain ⟨j,inc,hj⟩ := TapeBufferReader.found
        (Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac))
      change j.val = i.val + 1 at hj
      rw [← hj] at rest after
      rw [ite_eq_left available]
      simp only [here,read,k_mul,k_add,e_mul_k,e_one,e_add,e_mul,square_ok,inc,bind_ok,
        field.K.ONE,cell,terms,coordinates,List.zipWith_cons_cons,List.foldl_cons]
      exact ih _ (advance x r) j rs rest after

theorem column (n : Nat) (rows : Rows) (pt : Slice field.E)
    (x : U64) (w : E) (zs : List E) (hr : rows.val = cells (n+1))
    (hz : pt.val = zs.map pack) :
    checked_domain.column rows.deref (pack w) x pt = ok (pack (weighted n zs w x)) := by
  exact walk rows.deref pt w x 0#usize (roots (n+1)) zs
    (by simp [Vec.deref,Slice.from_val,hr,cells]) (by simpa using hz)

end
end Compact.Portable.WhirDomain
