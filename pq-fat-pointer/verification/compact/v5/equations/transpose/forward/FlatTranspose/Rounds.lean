module
public import FlatTranspose.Simulation
public import FlatTranspose.Scheduled
public import FlatTranspose.Eval
@[expose] public section
namespace FlatTranspose
open ScalarBridge FlatProtocol
noncomputable section

theorem fold_sim {α β γ : Type} (xs : List α) (f : β → α → β) (g : γ → α → γ)
    (R : β → γ → Prop) (p : β) (q : γ) (h : R p q)
    (step : ∀ p q x, R p q → R (f p x) (g q x)) :
    R (xs.foldl f p) (xs.foldl g q) := by
  induction xs generalizing p q with
  | nil => exact h
  | cons x xs ih => exact ih _ _ (step p q x h)

def Related (v : Store) (p : Slots × Plan) (q : AllState) : Prop :=
  p.1.size = 16 ∧ q.1 = p.1.map (word v) ∧ Rel v p.2 q.2

theorem reindex (m : Slots) (v : Store) (h : m.size = 16) :
    permutation.map (fun i => (m.map (word v))[i]?.getD #[]) =
    (permutation.map (sl m)).map (word v) := by
  have hperm : ∀ i : Fin permutation.size, permutation[i.val]'i.isLt < 16 := by decide +kernel
  apply Array.ext
  · simp
  · intro i hi hj
    have hi' : i < permutation.size := by simpa using hi
    simp only [Array.getElem_map]
    exact sl_map m v _ (by rw [h]; exact hperm ⟨i,hi'⟩)

theorem simulate_round (arr : Array Nat) (v : Store) (hm : memory arr v)
    (p : Slots × Plan) (q : AllState) (i : Nat) (h : Related v p q) :
    Related v (compileRound p i) (round arr q i) := by
  obtain ⟨hlen,hmsg,hrel⟩ := h
  simp only [Related, compileRound, round, Array.size_map, hmsg]
  refine ⟨rfl,reindex _ _ hlen,?_⟩
  apply fold_sim _ _ _ (Rel v) _ _ hrel
  intro a b pass h₁
  apply fold_sim _ _ _ (Rel v) _ _ h₁
  intro x y col h₂
  apply fold_sim _ _ _ (Rel v) _ _ h₂
  intro t u rot
  exact simulate arr v hm p.1 pass col t u rot

def values (row : Nat → E) (active : E) := run 376 tape (inputs row active)

def Reads (arr : Array Nat) (row : Nat → E) : Prop :=
  ∀ i, i < 11904 → arr[i]?.getD 0 = scalar (row i)

theorem below_inputs (row : Nat → E) (active : E) (i j : Nat) (hi : i < 372) :
    values row active i j = row (32*i+j) := by
  rw [values, run_below _ _ _ _ (by omega), inputs, ite_eq_left hi]

theorem values_read (arr : Array Nat) (row : Nat → E) (active : E) (h : Reads arr row) :
    memory arr (values row active) := by
  intro i j hi hj
  rw [below_inputs _ _ _ _ hi]
  exact h _ (by omega)

theorem raw_word (arr : Array Nat) (v : Store) (hm : memory arr v) (i : Nat) (hi : i < 372) :
    raw arr i = word v i := by
  unfold raw word
  apply congrArg Array.ofFn
  funext j
  exact hm i j.val hi j.isLt

theorem seed_correct (arr : Array Nat) (row : Nat → E) (active : E) (hr : Reads arr row) :
    Related (values row active) initial (seedState arr (scalar active)) := by
  let v := values row active
  have hm := values_read arr row active hr
  have m : ∀ i : Fin 16, sl initial.1 i.val = i.val+8 := by decide +kernel
  have s : ∀ i : Fin 16, sl initial.2.s i.val =
      if i.val < 8 then i.val else if i.val ≥ 12 then i.val+12 else 372+(i.val-8) := by decide +kernel
  refine ⟨rfl,?_,?_⟩
  · apply Array.ext
    · simp [seedState]; rfl
    · intro i hi hj
      have hi' : i<16 := by simpa [seedState] using hi
      have he := m ⟨i,hi'⟩
      simp only [sl, Array.getElem?_eq_getElem (show i < initial.1.size from hi'), Option.getD_some] at he
      simp only [seedState, Array.getElem_ofFn, Array.getElem_map]
      rw [show initial.1[i] = i+8 from he, raw_word _ _ hm _ (by omega)]
  intro _
  refine ⟨?_,rfl,run_ready 376 tape (inputs row active) shape.2.1,?_⟩
  · apply Array.ext
    · simp [seedState]; rfl
    · intro i hi hj
      have hi' : i<16 := by simpa [seedState] using hi
      have he := s ⟨i,hi'⟩
      change sl initial.2.s i = (if i < 8 then i else if i ≥ 12 then i+12 else 372+(i-8)) at he
      rw [sl, Array.getElem?_eq_getElem (show i < initial.2.s.size from hi'),Option.getD_some] at he
      simp only [seedState, Array.getElem_ofFn, Array.getElem_map, he]
      split
      · exact raw_word _ _ hm _ (by omega)
      split
      · exact raw_word _ _ hm _ (by omega)
      unfold word
      apply congrArg Array.ofFn
      funext j
      rw [values,run_below _ _ _ _ (by omega),inputs,ite_eq_right (show ¬372+(i-8)<372 by omega),
        Nat.add_sub_cancel_left]
      split <;> rfl
  · simp [seedState,initial]

theorem rounds_agree (arr : Array Nat) (row : Nat → E) (active : E) (hr : Reads arr row) :
    let result := (List.range 7).foldl (round arr) (seedState arr (scalar active))
    let v := values row active
    result.2.1 = completed.2.s.map (word v) ∧
    result.2.2.toList = (adderList v tape).map readTriple := by
  have h := fold_sim (List.range 7) compileRound (round arr) (Related (values row active)) _ _
    (seed_correct arr row active hr) (simulate_round arr _ (values_read arr row active hr))
  obtain ⟨hs,_,_,ht⟩ := h.2.2 schedule_cert.1
  change _ ++ (adderList _ completed.2.rest).map readTriple = _ at ht
  rw [schedule_cert.2.1, adderList, List.map_nil, List.append_nil] at ht
  exact ⟨hs,ht⟩

end
end FlatTranspose
