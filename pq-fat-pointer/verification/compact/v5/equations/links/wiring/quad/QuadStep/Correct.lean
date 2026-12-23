module
public import QuadStep.Level
@[expose] public section
namespace QuadStep
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup RustCall FlatProtocol PlanCost
noncomputable section
set_option maxRecDepth 2048

def decode (nodes : Buffer) : Nodes := nodes.val.map (Option.map (fun j => j.val))

theorem decode_length (nodes : Buffer) : (decode nodes).length = nodes.val.length := by
  simp [decode]

theorem decode_ready (nodes : Buffer) : Ready nodes (decode nodes) 0 := by
  intro i _ hi
  rw [decode_length] at hi
  refine ⟨hi,?_⟩
  rw [read,decode,List.getElem?_map,List.getElem?_eq_getElem hi];rfl

theorem output (nodes : Buffer) (xs : Nodes) (hc : Ready nodes xs 0)
    (hl : xs.length = 1) (hv : Valid xs) (hf : Full xs) :
    ∃ i, nodes.index_usize 0#usize = ok (some i) ∧ i.val < 561 ∧
      xs.head?.join.getD 0 = i.val := by
  obtain ⟨hi,hx⟩ := hc 0 (by omega) (by omega)
  obtain ⟨x,hget,he⟩ := RustYmm.of_spec (Slice.index_usize_spec nodes 0#usize hi)
  have hval : x.map (fun j => j.val) = read xs 0 := by rw [he];exact hx
  cases x with
  | none =>
    cases xs with
    | nil => contradiction
    | cons a xs =>
      change none = a at hval
      subst a; simp [Full] at hf
  | some i =>
    refine ⟨i,hget,hv 0 i.val hval.symm,?_⟩
    rw [List.head?_eq_getElem?]
    change (read xs 0).getD 0 = _
    rw [←hval];rfl

theorem quad_correct {r e : Row → E} {xs : Tape} (b : Builder Evaluation)
    (nodes : Buffer) (d : Nat)
    (base : U64) (shift : U32) (key : FlatSpec.Bytes)
    (hk : matchesKey b.key key) (hn : b.next.val + cost nodes.val.length d ≤ 561)
    (align : 2^(shift.val+2) ∣ base.val) (hs : shift.val ≤ 4)
    (hl : 1 ≤ d) (hdepth : d ≤ 3)
    (hc : Valid (decode nodes)) (hd : nodes.val.length = 4^d)
    (hj : nodes.val.length/4 ≤ 2^shift.val) (record : Recorded r e xs b.sink) :
    ∃ i t buf cs,
      root eval b nodes base shift = ok (i,t,buf) ∧ i.val < 561 ∧
      t.next.val = b.next.val + cost nodes.val.length d ∧ t.key = b.key ∧
      run b.sink cs = ok t.sink ∧ Recorded r e (cs.foldl emit xs) t.sink ∧
      (Algebra.quad key (decode nodes) base.val shift.val d).run
        (planned b.next xs) = (i.val,planned t.next (cs.foldl emit xs)) := by
  have hn' : nodes.val.length ≤ 64 := by
    rw [hd]
    exact Nat.pow_le_pow_right (by decide) hdepth
  obtain ⟨t,buf,cs,out,ht,tn,tk,ta,tr,tp,ty,yg,yf,yo⟩ :=
    levels_ok b nodes nodes.len (decode nodes) d base 0#u64 shift key hk
      (by rw [decode_length];exact hn) align hs (by change 0+d ≤ 4;omega) hc
      (by rw [Slice.len_val,decode_length]) (by rw [decode_length];exact hd)
      (by rw [decode_length];exact hn') (by rw [decode_length];exact hj) (decode_ready nodes) record
  obtain ⟨i,hi,iv,io⟩ := output buf out yo ty yg (yf (.inl hl))
  rw [decode_length] at tn
  refine ⟨i,t,buf,cs,?_,iv,tn,tk,ta,tr,?_⟩
  · rw [root,Builder.quad]
    simp only [ht,bind_ok]
    change Std.bind (Slice.index_usize buf 0#usize) _ = _
    rw [hi,bind_ok,core.option.Option.unwrap,ofOption,bind_ok]
  · simp only [show (0#u64 : U64).val = 0 by rfl] at tp
    rw [quad_eq,PlanCost.bind,PlanCost.ret]
    simp [_root_.Std.Legacy.Range.forIn_eq_forIn_range',_root_.Std.Legacy.Range.size,tp,io]

theorem concrete_cost : cost 16 2 = 5 ∧ cost 64 3 = 21 := by decide
end
end QuadStep
