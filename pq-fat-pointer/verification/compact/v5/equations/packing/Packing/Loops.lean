module
public import Packing.Funs
public import Packing.PackWeights
@[expose] public section
namespace RustPackCoeff
open Aeneas Aeneas.Std Aeneas.Std.WP Result
open FlatProtocol ScalarBridge

def value (x : ops.F192) := scalar (RustWide.toE x)

local instance : Inhabited ops.F192 := ⟨⟨0#u64,0#u64,0#u64⟩⟩

def coeffAt (calls words : Slice ops.F192) (groups i : Nat) : Scalar :=
  Algebra.mul (value (calls.val[i % groups]!)) (value (words.val[i / groups]!))

def entries (calls words : Slice ops.F192) (groups i : Nat) : Nat → List Scalar
  | 0 => []
  | n + 1 => coeffAt calls words groups i :: entries calls words groups (i + 1) n

theorem populate (c w : Slice ops.F192) (g limit : Usize)
    (v : alloc.vec.Vec ops.F192) (count : Nat)
    (next : v.val.length + count = limit.val) (nonzero : 0 < g.val)
    (calls : g.val ≤ c.val.length) (words : limit.val ≤ w.val.length * g.val) :
    spec (packed_coefficients_loop0 c w g limit v) fun out =>
      out.val.length = limit.val ∧
        out.val.map value = v.val.map value ++ entries c w g.val v.val.length count := by
  induction count generalizing v with
  | zero =>
    rw [packed_coefficients_loop0.eq_def]
    have stop : ¬ alloc.vec.Vec.len v < limit := by
      change ¬ (alloc.vec.Vec.len v).val < limit.val
      scalar_tac
    simp [stop, spec_ok, entries]
    omega
  | succ n ih =>
    rw [packed_coefficients_loop0.eq_def]
    have more : alloc.vec.Vec.len v < limit := by
      change (alloc.vec.Vec.len v).val < limit.val
      scalar_tac
    rw [ite_eq_left more]
    have index : (alloc.vec.Vec.len v).val = v.val.length := alloc.vec.Vec.len_val v
    apply spec_bind (UScalar.rem_spec (alloc.vec.Vec.len v) (y := g) (by omega))
    intro i hi
    have in_c : i.val < c.val.length := by
      rw [hi]; exact (Nat.mod_lt _ nonzero).trans_le calls
    apply spec_bind (Slice.index_usize_spec c i in_c)
    intro x hx
    apply spec_bind (Usize.div_spec (alloc.vec.Vec.len v) (y := g) (by omega))
    intro j hj
    have in_w : j.val < w.val.length := by
      rw [hj, index, Nat.div_lt_iff_lt_mul nonzero]
      omega
    apply spec_bind (Slice.index_usize_spec w j in_w)
    intro y hy
    obtain ⟨field, hm, hv⟩ := RustWide.mul_correct x y
    change spec (do
      let _ ← RustWide.mul x y
      _) _
    rw [hm, bind_ok]
    apply spec_bind (alloc.vec.Vec.push_spec v field (by scalar_tac))
    intro u hu
    have ln : u.val.length = v.val.length + 1 := by simp [hu]
    apply spec_mono (ih u (by omega))
    rintro out ⟨hl, hs⟩
    have hx' : c.val[v.val.length % g.val]! = x := by
      rw [← index, ← hi]
      simp [List.getElem?_eq_getElem in_c, hx]
    have hy' : w.val[v.val.length / g.val]! = y := by
      rw [← index, ← hj]
      simp [List.getElem?_eq_getElem in_w, hy]
    exact ⟨hl, by simp [hs, entries, coeffAt, hx', hy', ← hv, value, hu, List.append_assoc]⟩

theorem pad (len : Usize) (v : alloc.vec.Vec ops.F192) (count : Nat)
    (size : v.val.length + count = len.val) :
    spec (packed_coefficients_loop1 len v) fun out =>
      out.val.map value = v.val.map value ++ List.replicate count 0 := by
  induction count generalizing v with
  | zero =>
    rw [packed_coefficients_loop1.eq_def]
    have stop : ¬ alloc.vec.Vec.len v < len := by
      change ¬ (alloc.vec.Vec.len v).val < len.val
      scalar_tac
    simp [stop, spec_ok]
  | succ n ih =>
    rw [packed_coefficients_loop1.eq_def]
    have more : alloc.vec.Vec.len v < len := by
      change (alloc.vec.Vec.len v).val < len.val
      scalar_tac
    simp only [ite_eq_left more, ops.F192.ZERO, bind_ok]
    apply spec_bind (alloc.vec.Vec.push_spec v _ (by scalar_tac))
    intro u hu
    have ln : u.val.length = v.val.length + 1 := by simp [hu]
    apply spec_mono (ih u (by omega))
    intro out ho
    have zero : value ⟨0#u64,0#u64,0#u64⟩ = 0 := rfl
    simpa only [hu, List.map_append, List.map_singleton, zero, List.replicate_succ,
      List.append_assoc, List.singleton_append] using ho


theorem table (calls words : Slice ops.F192) (g high : Usize) (groups : 0 < g.val)
    (callsFit : g.val ≤ calls.val.length) (wordsFit : 3 ≤ words.val.length)
    (bits : high.val < UScalarTy.Usize.numBits) (room : 3 * g.val ≤ 2 ^ high.val) :
    spec (packed_coefficients calls words g high) fun out =>
      out.val.map value =
        entries calls words g.val 0 (3 * g.val) ++ List.replicate (2 ^ high.val - 3 * g.val) 0 := by
  unfold packed_coefficients
  apply spec_bind (Usize.ShiftLeft_spec 1#usize high bits)
  intro len hlen
  have len_eq : len.val = 2 ^ high.val := by
    rw [hlen.1, show (1#usize : Usize).val = 1 by rfl, Nat.shiftLeft_eq, Nat.one_mul,
      Usize.size, Usize.numBits, Nat.mod_eq_of_lt (Nat.pow_lt_pow_right (by decide) bits)]
  have range : (3#usize).val * g.val ≤ Usize.max := by
    change 3 * g.val ≤ Usize.max
    have hm : len.val ≤ Usize.max := by scalar_tac
    omega
  apply spec_bind (Usize.mul_spec (x := 3#usize) (y := g) range)
  intro populated hp
  change populated.val = 3 * g.val at hp
  have high_bound : populated ≤ len := by
    change populated.val ≤ len.val
    simpa [hp, len_eq] using room
  apply spec_bind ((spec_massert (P := fun _ => True) (populated ≤ len)).mpr ⟨high_bound, trivial⟩)
  intro _ _
  let initial := alloc.vec.Vec.with_capacity ops.F192 len
  have empty : initial.val = [] := rfl
  have cap : populated.val ≤ words.val.length * g.val := by
    rw [hp]
    exact Nat.mul_le_mul_right _ wordsFit
  apply spec_bind (populate calls words g populated initial populated.val (by simp [empty])
    groups callsFit cap)
  intro values hvalues
  have budget : values.val.length + (len.val - populated.val) = len.val := by
    rw [hvalues.1]
    exact Nat.add_sub_of_le high_bound
  apply spec_mono (pad len values _ budget)
  intro output proof
  simpa [hvalues.2, empty, hp, len_eq] using proof


theorem entries_idx (c w : Slice ops.F192) (groups first count : Nat) :
    entries c w groups first count =
      (List.range' first count).map (coeffAt c w groups) := by
  induction count generalizing first with
  | zero => rfl
  | succ k ih =>
    rw [entries, List.range'_succ, List.map_cons, ih]

theorem table_eq (c w : Slice ops.F192) (g high : Usize) (point : Algebra.Point) (block : Nat)
    (gpos : 0 < g.val) (cfit : g.val ≤ c.val.length) (wfit : 3 ≤ w.val.length)
    (bits : high.val < UScalarTy.Usize.numBits) (room : 3 * g.val ≤ 2 ^ high.val)
    (callWeights : ∀ i : Nat, i < g.val →
      value c.val[i]! = Algebra.atIndex (point.drop (8 + block)) i)
    (wordWeights : ∀ i : Nat, i < 3 →
      value w.val[i]! = Algebra.atIndex ((point.drop 6).take 2) i) :
    spec (packed_coefficients c w g high) fun out =>
      out.val.map value = Compact.Packing.coefficients g.val block high.val point := by
  apply spec_mono (table c w g high gpos cfit wfit bits room)
  intro out hout
  have order : entries c w g.val 0 (3 * g.val) = Compact.Packing.strips g.val block point := by
    rw [entries_idx, ← List.range_eq_range', Compact.Packing.strips]
    apply List.map_congr_left
    intro i member
    have hi := List.mem_range.mp member
    unfold coeffAt
    rw [callWeights _ (Nat.mod_lt _ gpos),
      wordWeights _ ((Nat.div_lt_iff_lt_mul gpos).mpr hi)]
  rw [order] at hout
  simpa [Compact.Packing.coefficients, Compact.Packing.strips] using hout

end RustPackCoeff
