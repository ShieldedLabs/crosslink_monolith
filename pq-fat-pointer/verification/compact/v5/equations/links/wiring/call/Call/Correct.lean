module
public import Call.Plan
@[expose] public section
namespace RustCall
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup FlatProtocol FlatProtocol.Algebra
noncomputable section

def planned (n : Idx) (xs : Tape) : Plan := ⟨n.val,xs.map assignment⟩

theorem emitted (i next : Idx) (hi : i.val < 561) (hn : next.val = i.val+1)
    (k : Key) (key : FlatSpec.Bytes) (hk : matchesKey k key)
    (counter : U64) (len : Idx) (hl : len.val ≤ 64)
    (j : Idx) (hlo : 4 ≤ j.val) (hhi : j.val ≤ 12) (hj : j.val = 4+len.val/8)
    (xs : Tape) :
    (Algebra.call key counter.val len.val).run (planned i xs) =
      (i.val,planned next ((commands i hi k counter (trailer len) j hlo hhi).foldl emit xs)) := by
  have test : (i != 2#usize) = (i.val != 2) := by
    rw [Bool.eq_iff_iff,bne_iff_ne,bne_iff_ne]
    apply not_congr
    exact ⟨fun h => by rw [h]; rfl,fun h => UScalar.eq_of_val_eq h⟩
  rw [← callWith_eq,←hj,planned,call_model _ _ _ _ _ _ hlo hhi]
  simp only [commands,test,planned,hn]
  split <;> simp only [List.foldl_cons,List.foldl_nil,emit,List.map_cons,assignment,scalar_embed,
    trailer_eq _ hl,suffix_eq _ _ hlo hhi,keys_eq _ k key hk]
  all_goals rfl

/-- Exact invocation of the Rust generic Builder on the extracted Evaluation
sink, for every key, counter, row and byte length from zero through 64. -/
theorem call_correct {r e : Row → E} {xs : Tape} (b : Builder Evaluation)
    (counter : U64) (len : Idx) (key : FlatSpec.Bytes) (hk : matchesKey b.key key)
    (hi : b.next.val < 561) (hl : len.val ≤ 64) (h : Recorded r e xs b.sink) :
    ∃ t : Builder Evaluation, ∃ cs : List Command,
      root evaluation b counter len = ok (b.next,t) ∧
      t.next.val = b.next.val + 1 ∧ t.key = b.key ∧
      run b.sink cs = ok t.sink ∧ Recorded r e (cs.foldl emit xs) t.sink ∧
      (Algebra.call key counter.val len.val).run (planned b.next xs) =
        (b.next.val,planned t.next (cs.foldl emit xs)) := by
  obtain ⟨next,j,hlo,hhi,hn,hj,hc⟩ := call_eq b counter len hi hl
  let cs := commands b.next hi b.key counter (trailer len) j hlo hhi
  obtain ⟨s,hs,hr⟩ := run_ok h cs
  refine ⟨{b with next := next, sink := s},cs,?_,hn,rfl,hs,hr,?_⟩
  · rw [root,hc,hs,bind_ok]
  · exact emitted _ _ hi hn _ _ hk _ _ hl _ hlo hhi hj xs
end
end RustCall
