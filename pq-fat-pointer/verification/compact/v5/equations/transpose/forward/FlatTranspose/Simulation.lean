module
public import FlatTranspose.Compiler
@[expose] public section

namespace FlatTranspose
open ScalarBridge FlatProtocol
noncomputable section

def Ready (v : Store) : Nat → List Op → Prop
  | _, [] => True
  | n, op :: rest => (∀ j, v n j = out v j op) ∧ Ready v (n+1) rest

theorem run_ready (n : Nat) (ops : List Op) (v : Store) (h : valid n ops) :
    Ready (run n ops v) n ops := by
  induction ops generalizing n v with
  | nil => trivial
  | cons op rest ih =>
    rw [valid, Bool.and_eq_true] at h
    rw [Ready]
    exact ⟨fun j => read_op _ _ _ _ j h.1,ih (n+1) (push v n op) h.2⟩

def Rel (v : Store) (p : Plan) (q : LaneState) : Prop :=
  p.ok → q.1 = p.s.map (word v) ∧ q.2.size = 32*p.num ∧ Ready v p.offset p.rest ∧
    q.2.toList ++ (adderList v p.rest).map readTriple = (adderList v tape).map readTriple

theorem sl_map (s : Slots) (v : Store) (i : Nat) (h : i < s.size) :
    (s.map (word v))[i]?.getD #[] = word v (sl s i) := by
  simp [sl, h]

theorem emitted_size (v : Store) (a b num : Nat) (gs : Array Algebra.Gate)
    (h : gs.size = 32*num) : (emitted v a b num gs 32).size = 32*(num+1) := by
  simp [emitted,h,Nat.mul_succ]

theorem simulate (arr : Array Nat) (v : Store) (hm : memory arr v)
    (m : Slots) (pass a : Nat) (p : Plan) (q : LaneState) (r : Rotation)
    (h : Rel v p q) :
    Rel v (advance m pass a p r) (lane arr (m.map (word v)) pass a q r) := by
  intro hok
  simp only [advance, Bool.and_eq_true, decide_eq_true_eq] at hok
  obtain ⟨⟨⟨⟨⟨⟨⟨hp,ha⟩,hb⟩,hc⟩,hd⟩,hi⟩,hn⟩,hop⟩ := hok
  obtain ⟨hs,hsize,hr,ht⟩ := h hp
  have hrest : p.rest = segment p.s m p.offset p.num pass a r ++ p.rest.drop 5 :=
    by rw [← hop, List.take_append_drop]
  rw [hrest] at hr ht
  simp only [segment, List.cons_append, List.nil_append, Ready] at hr
  obtain ⟨h₁,h₂,h₃,h₄,h₅,tail⟩ := hr
  have hs₁ := adder_op arr v _ _ _ _ q.2 hsize hm (by omega) h₁
  let ab := emitted v (sl p.s a) (sl p.s (4+(a+pass)%4)) p.num q.2 32
  let va := emitted v p.offset (sl m (8*pass+2*a+r.1)) (p.num+1) ab 32
  have hab : ab.size = 32*(p.num+1) := emitted_size _ _ _ _ _ hsize
  have hva : va.size = 32*(p.num+1+1) := emitted_size _ _ _ _ _ hab
  have hs₂ := adder_op arr v _ _ _ _ ab hab hm (by omega) h₂
  have hs₃ := mix_op v _ _ _ _ h₃
  have hs₄ := adder_op arr v _ _ _ _ va hva hm hn h₄
  have hs₅ := mix_op v _ _ _ _ h₅
  unfold ab at hs₂
  unfold va ab at hs₄
  simp only [lane, hs, sl_map p.s v a ha, sl_map p.s v _ hb, sl_map p.s v _ hc,
    sl_map p.s v _ hd, sl_map m v _ hi, hs₁, hs₂, hs₃, hs₄, hs₅, advance]
  refine ⟨?_,?_,tail,?_⟩
  · simp only [Array.map_setIfInBounds]
  · exact emitted_size _ _ _ _ _ hva
  · simp only [segment, List.cons_append, List.nil_append, adderList, List.map_append,
      List.map_map, Function.comp_def] at ht
    simpa only [emitted, List.toList_toArray, List.append_assoc] using ht

end
end FlatTranspose
