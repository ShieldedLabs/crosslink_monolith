module
public import Ring.Mapped
@[expose] public section
namespace RustRing
open Aeneas Aeneas.Std Aeneas.Std.WP Result ScalarBridge Compact.Ring
noncomputable section

def factors (xs ys : List E) : List E :=
  xs.zipWith (fun x y => plus (plus one x) y) ys

def innerWeight (acc : E) (xs ys : List E) : E := (factors xs ys).foldl times acc

theorem basis_inner (q : Slice E) (power : alloc.vec.Vec E) (acc : E)
    (j : Usize) (count : Nat) (shape : power.val.length = q.val.length)
    (size : j.val + count = q.val.length) :
    spec (ring_weight_loop0_loop0 q power acc j) fun (out, t) =>
      out.val = power.val.take j.val ++ (power.val.drop j.val).map (frob 1) ∧
      t = innerWeight acc (power.val.drop j.val) (q.val.drop j.val) := by
  induction count generalizing power acc j with
  | zero =>
    have stop : ¬ j < q.len := by
      change ¬ j.val < q.len.val
      scalar_tac
    have jq : j.val = q.val.length := by omega
    rw [ring_weight_loop0_loop0.eq_def]
    simp [stop, jq, ← shape, spec_ok, innerWeight, factors]
  | succ n ih =>
    have go : j < q.len := by
      change j.val < q.len.val
      scalar_tac
    rw [ring_weight_loop0_loop0.eq_def, ite_eq_left go]
    have pq : j.val < q.val.length := by omega
    have pp : j.val < power.val.length := by omega
    apply spec_bind (alloc.vec.Vec.index_usize_spec power j pp)
    intro value hv
    simp only [field.E.ONE, add_model, bind_ok]
    apply spec_bind (Slice.index_usize_spec q j pq)
    intro challenge hc
    simp only [field.E.Insts.CoreOpsArithMulAssignE.mul_assign,
      mul_model, square_model, bind_ok]
    apply spec_bind (generic_index_mut power j pp)
    rintro ⟨original, put⟩ ⟨_, hput⟩
    let squared := times value value
    have put_val : (put squared).val = (power.set j squared).val :=
      (hput _).trans (set_values _ _ _).symm
    apply spec_bind (Usize.add_spec (x := j) (y := 1#usize) (by scalar_tac))
    intro k hk
    change k.val = j.val + 1 at hk
    have count : k.val + n = q.val.length := by omega
    have shaped : (put squared).val.length = q.val.length := by rw [put_val, set_length, shape]
    apply spec_mono (ih _ _ k shaped count)
    rintro ⟨out, claim⟩ ⟨ho, hclaim⟩
    simp only [hk, put_val,
      set_prefix power j squared pp, set_suffix, List.append_assoc] at ho hclaim
    refine ⟨?_,?_⟩
    · rw [ho, List.drop_eq_getElem_cons pp]
      simp only [List.map_cons, List.singleton_append, squared, hv]
      rfl
    · rw [hclaim, List.drop_eq_getElem_cons pp, List.drop_eq_getElem_cons pq]
      simp only [innerWeight, factors, List.zipWith_cons_cons, List.foldl_cons, hv, hc]

def basisSum (q : List E) : List E → E → List E → E
  | [], acc, _ => acc
  | c :: cs, acc, row =>
    basisSum q cs (plus acc (innerWeight c row q)) (row.map (frob 1))

theorem basis_loop (q c : Slice E) (acc : E) (power : alloc.vec.Vec E) (i : Usize)
    (count : Nat) (shape : power.val.length = q.val.length) (size : i.val + count = c.val.length) :
    spec (ring_weight_loop0 q c acc power i) fun out =>
      out = basisSum q.val (c.val.drop i.val) acc power.val := by
  induction count generalizing i acc power with
  | zero =>
    have stop : ¬ i < c.len := by
      change ¬ i.val < c.len.val
      scalar_tac
    have empty : c.val.drop i.val = [] := by apply List.drop_eq_nil_of_le; omega
    rw [ring_weight_loop0.eq_def]
    simp [stop, spec_ok, empty, basisSum]
  | succ n ih =>
    have go : i < c.len := by
      change i.val < c.len.val
      scalar_tac
    rw [ring_weight_loop0.eq_def, ite_eq_left go]
    have bound : i.val < c.val.length := by omega
    apply spec_bind (Slice.index_usize_spec c i bound)
    intro weight hw
    apply spec_bind (basis_inner q power weight 0#usize q.val.length shape (by simp))
    rintro ⟨out,claim⟩ ⟨ho,hc⟩
    simp only [field.E.Insts.CoreOpsArithAddAssignE.add_assign, add_model, bind_ok]
    apply spec_bind (Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac))
    intro k hk
    change k.val = i.val + 1 at hk
    have shape' : out.val.length = q.val.length := by simp [ho, shape]
    have n' : k.val + n = c.val.length := by omega
    apply spec_mono (ih _ _ _ shape' n')
    intro result hr
    rw [hr, ho, hc, hk, hw, List.drop_eq_getElem_cons bound]
    rfl

theorem ring_basis (r q c : Slice E) (shape : r.val.length = q.val.length) :
    spec (ring_weight r q c) fun out => out = basisSum q.val c.val zero r.val := by
  unfold ring_weight
  have lens : r.len = q.len := UScalar.eq_of_val_eq (by simpa [Slice.len_val] using shape)
  apply spec_bind ((spec_massert (P := fun _ => True) _).mpr ⟨lens, trivial⟩)
  intro _ _
  simp only [field.E.ZERO, bind_ok]
  apply spec_bind (alloc.slice.Slice.to_vec_spec field.E.Insts.CoreCloneClone r (by intro _ _; rfl))
  intro powers hp
  have h : powers.val = r.val := congrArg Slice.val hp.symm
  apply spec_mono (basis_loop q c zero powers 0#usize c.val.length (by rw [h, shape]) (by simp))
  intro out ho
  simpa [h] using ho

end
end RustRing
