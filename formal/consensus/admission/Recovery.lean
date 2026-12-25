import Std

/- Conditional progress after stabilization. Use a single clock unit throughout.
   The witness identifies the candidate and attempt. A transport handoff may
   bind a session to that attempt. All later observations must use that binding.
   Predicates denote events, not persistent facts. -/
namespace Recovery

abbrev Event (Key : Type) := Key → Nat → Prop

def Leads {Key : Type} (stable : Nat) (p q : Event Key) (gap : Nat) : Prop :=
  ∀ k t, stable ≤ t → p k t → ∃ u, t ≤ u ∧ u ≤ t + gap ∧ q k u

theorem compose {Key : Type} {s a b : Nat} {p q r : Event Key}
    (first : Leads s p q a) (second : Leads s q r b) :
    Leads s p r (a + b) := by
  intro k t hst hp
  obtain ⟨u, htu, hu, hq⟩ := first k t hst hp
  obtain ⟨v, huv, hv, hr⟩ := second k u (by omega) hq
  exact ⟨v, by omega, by omega, hr⟩

-- The selected honest opportunity is external. An unbounded wait for it
-- cannot be charged to any local stage or to the retry deadline.
theorem useful {Key : Type} {stable : Nat}
    {offer request admitted accepted authenticated queued selected completed verified : Event Key}
    {a b c d e f g h : Nat}
    (dial : Leads stable offer request a)
    (localCapacity : Leads stable request admitted b)
    (transport : Leads stable admitted accepted c)
    (identity : Leads stable accepted authenticated d)
    (ingress : Leads stable authenticated queued e)
    (schedule : Leads stable queued selected f)
    (work : Leads stable selected completed g)
    (check : Leads stable completed verified h) :
    Leads stable offer verified (a + b + c + d + e + f + g + h) :=
  compose (compose (compose (compose (compose (compose (compose dial localCapacity)
    transport) identity) ingress) schedule) work) check

-- Uniform bound on elapsed time from the first eligible round only if
-- each failed round includes its entire cooldown and retry wait.
inductive Retry {Key : Type} (offer : Event Key) (cost : Nat) : Nat → Nat → Prop where
  | ready (k : Key) (t : Nat) : offer k t → Retry offer cost 0 t
  | wait (n t u : Nat) : t ≤ u → u ≤ t + cost →
      Retry offer cost n u → Retry offer cost (n + 1) t

theorem afterRetries {Key : Type} {s gap cost : Nat} {p q : Event Key}
    (service : Leads s p q gap) {n t : Nat}
    (started : s ≤ t) (chain : Retry p cost n t) :
    ∃ k u, t ≤ u ∧ u ≤ t + n * cost + gap ∧ q k u := by
  induction chain with
  | ready k t hp =>
    obtain ⟨u, htu, hu, hq⟩ := service k t started hp
    exact ⟨k, u, htu, by simpa using hu, hq⟩
  | wait n t v htv hv _ ih =>
    obtain ⟨i, u, hvu, hu, hq⟩ := ih (by omega)
    rw [Nat.succ_mul]
    exact ⟨i, u, by omega, by omega, hq⟩

-- Eventual independent offers need not have a finite maximum delay.
-- The conclusion supplies no uniform deadline from stabilization.
theorem eventual {Key : Type} {s gap : Nat} {p q : Event Key}
    (service : Leads s p q gap) (supplied : ∃ k t, s ≤ t ∧ p k t) :
    ∃ k u, s ≤ u ∧ q k u := by
  obtain ⟨k, t, hst, hp⟩ := supplied
  obtain ⟨u, htu, _, hq⟩ := service k t hst hp
  exact ⟨k, u, by omega, hq⟩

-- Countermodels. A live selection rule can be vacuously fair if nothing
-- reaches it. A result for a different session cannot finish this attempt.
example : Leads 0 (fun (_ : Bool) _ => False) (fun _ _ => False) 0 ∧
    ¬ Leads 0 (fun (_ : Bool) _ => True) (fun _ _ => False) 100 := by
  constructor
  · intro _ _ _ h
    contradiction
  · intro h
    obtain ⟨_, _, _, bad⟩ := h true 0 (by decide) trivial
    exact bad

example : ¬ Leads 0 (fun (k : Bool) _ => k = true) (fun k _ => k = false) 100 := by
  intro h
  obtain ⟨_, _, _, bad⟩ := h true 0 (by decide) rfl
  contradiction

-- For any proposed deadline the first opportunity can arrive later,
-- even when every offered attempt completes immediately.
example (deadline : Nat) :
    ∃ p : Event Unit, (∃ t, p () t) ∧ Leads 0 p p 0 ∧
      ¬ ∃ u, u ≤ deadline ∧ p () u := by
  refine ⟨fun _ t => t = deadline + 1, ⟨_, rfl⟩, ?_, ?_⟩
  · intro k t _ hp
    exact ⟨t, by omega, by omega, hp⟩
  · rintro ⟨u, hu, he⟩
    change u = deadline + 1 at he
    omega

-- Deterministic opportunity budget within one service window. Sources and
-- address groups are distinct classifications of the SAME attempt list.
-- Counts must include repeated keys. Missing or untrusted provenance belongs
-- in the residual unless already covered by a controlled classification.
section Exposure
variable {α : Type}

private theorem unionCount (xs : List α) (p q : α → Bool) :
    xs.countP (fun x => p x || q x) ≤ xs.countP p + xs.countP q := by
  induction xs with
  | nil => simp
  | cons x xs ih =>
    simp only [List.countP_cons]
    cases h : p x <;> cases k : q x <;> simp <;> omega

theorem exposure (xs : List α) (label : α → Nat) (controlled : List Nat) (cap : Nat)
    (limited : ∀ id ∈ controlled, xs.countP (fun x => label x == id) ≤ cap) :
    xs.countP (fun x => controlled.contains (label x)) ≤ controlled.length * cap := by
  induction controlled with
  | nil => simp
  | cons id rest ih =>
    have here := limited id (by simp)
    have later := ih (by intro k h; exact limited k (by simp [h]))
    simp only [List.contains_cons, List.length_cons, Nat.succ_mul]
    exact Nat.le_trans (unionCount _ _ _) (by omega)

-- An eligible honest endpoint and bounded service outside the exclusions
-- are premises. Unknown ownership cannot be inferred from labels alone.
theorem independentWitness (xs : List α) (source group : α → Nat)
    (badSources badGroups : List Nat) (perSource perGroup failures : Nat)
    (excluded : α → Bool) (verified : α → Prop)
    (sc : ∀ i ∈ badSources, xs.countP (fun x => source x == i) ≤ perSource)
    (gc : ∀ i ∈ badGroups, xs.countP (fun x => group x == i) ≤ perGroup)
    (other : xs.countP excluded ≤ failures)
    (service : ∀ x ∈ xs, source x ∉ badSources → group x ∉ badGroups →
      excluded x = false → verified x)
    (enough : badSources.length * perSource + badGroups.length * perGroup +
      failures < xs.length) :
    ∃ x ∈ xs, source x ∉ badSources ∧ group x ∉ badGroups ∧
      excluded x = false ∧ verified x := by
  let p := fun x => badSources.contains (source x)
  let q := fun x => badGroups.contains (group x)
  have hs : xs.countP p ≤ _ := exposure xs source badSources perSource sc
  have hg : xs.countP q ≤ _ := exposure xs group badGroups perGroup gc
  have hu := unionCount xs p q
  have hv := unionCount xs (fun x => p x || q x) excluded
  apply Classical.byContradiction
  intro lack
  have all : xs.countP (fun x => (p x || q x) || excluded x) = xs.length := by
    apply List.countP_eq_length.mpr
    intro x hx
    simp only [p, q, Bool.or_eq_true, List.contains_iff_mem]
    by_cases a : source x ∈ badSources
    · exact Or.inl (Or.inl a)
    by_cases b : group x ∈ badGroups
    · exact Or.inl (Or.inr b)
    cases c : excluded x
    · exact False.elim (lack ⟨x, hx, a, b, c, service x hx a b c⟩)
    · exact Or.inr rfl
  omega

-- Apply the exposure test to eligible offers after stabilization. The
-- service relation may be obtained from useful using the same attempt key.
theorem windowDelivery (xs : List α) (source group time : α → Nat)
    (badSources badGroups : List Nat) (perSource perGroup failures : Nat)
    (excluded : α → Bool) (offer verified : Event α) (start width gap : Nat)
    (sc : ∀ i ∈ badSources, xs.countP (fun x => source x == i) ≤ perSource)
    (gc : ∀ i ∈ badGroups, xs.countP (fun x => group x == i) ≤ perGroup)
    (other : xs.countP excluded ≤ failures)
    (eligible : ∀ x ∈ xs, source x ∉ badSources → group x ∉ badGroups →
      excluded x = false → start ≤ time x ∧ time x ≤ start + width ∧ offer x (time x))
    (enough : badSources.length * perSource + badGroups.length * perGroup +
      failures < xs.length)
    (service : Leads start offer verified gap) :
    ∃ x ∈ xs, ∃ u, start ≤ u ∧ u ≤ start + width + gap ∧ verified x u := by
  obtain ⟨x, hx, _, _, _, lo, hi, offered⟩ :=
    independentWitness xs source group badSources badGroups perSource perGroup
      failures excluded _ sc gc other eligible enough
  obtain ⟨u, left, right, done⟩ := service x (time x) lo offered
  exact ⟨x, hx, u, by omega, by omega, done⟩

-- Equality is insufficient, even with separate one-attempt caps.
example : ¬ ∃ x ∈ ([(0, 1), (1, 0), (2, 2)] : List (Nat × Nat)),
    x.1 ≠ 0 ∧ x.2 ≠ 0 ∧ x ≠ (2, 2) := by decide
end Exposure

-- Logical transcription of policy_model.py::observe. Natural subtraction is
-- saturated, matching max(0, cooldown - 1); parameters are positive below.
namespace Diagnostic

noncomputable section
attribute [local instance] Classical.propDecidable

structure Monitor where
  quiet : Nat := 0
  cooldown : Nat := 0
  confirmations : Nat := 0
  elevated : Prop := False

def observe (s : Monitor) (verified : Bool) (threshold spacing required : Nat)
    (bypass : Bool := false) : Monitor × Prop :=
  let quiet := if verified then 0 else min threshold (s.quiet + 1)
  let confirmations := if verified then min required (s.confirmations + 1) else 0
  let elevated := (s.elevated ∨ quiet = threshold) ∧ confirmations < required
  let probe := elevated ∧ verified = false ∧ (bypass = true ∨ s.cooldown = 0)
  (⟨quiet, if probe then spacing - 1 else s.cooldown - 1,
    confirmations, elevated⟩, probe)

-- Iteration counts completed observation intervals, starting at zero.
def misses (threshold spacing required : Nat) : Nat → Monitor → Monitor
  | 0, s => s
  | n + 1, s => (observe (misses threshold spacing required n s) false
      threshold spacing required).1

def responses (threshold spacing required : Nat) : Nat → Monitor → Monitor
  | 0, s => s
  | n + 1, s => (observe (responses threshold spacing required n s) true
      threshold spacing required).1

theorem misses_quiet (threshold spacing required n : Nat) (s : Monitor) :
    (misses threshold spacing required n s).quiet ≥ min threshold n := by
  induction n with
  | zero => simp [misses]
  | succ n ih =>
    simp only [misses, observe, Bool.false_eq_true, ↓reduceIte]
    omega

-- Detection is bounded by threshold observations even from arbitrary state.
theorem detect (threshold spacing required : Nat) (s : Monitor)
    (ht : 0 < threshold) (hr : 0 < required) :
    (misses threshold spacing required threshold s).elevated := by
  obtain ⟨n, rfl⟩ := Nat.exists_eq_succ_of_ne_zero (by omega : threshold ≠ 0)
  have h := misses_quiet (n + 1) spacing required n s
  simp only [Nat.succ_eq_add_one] at *
  simp only [misses, observe, Bool.false_eq_true, ↓reduceIte]
  constructor
  · right; omega
  · exact hr

theorem responses_confirmations (threshold spacing required n : Nat) (s : Monitor) :
    (responses threshold spacing required n s).confirmations ≥ min required n := by
  induction n with
  | zero => simp [responses]
  | succ n ih =>
    simp only [responses, observe, ↓reduceIte]
    omega

-- Every independently verified interval contributes, regardless of tip motion.
theorem exit_after_responses (threshold spacing required : Nat) (s : Monitor)
    (hr : 0 < required) :
    ¬ (responses threshold spacing required required s).elevated := by
  obtain ⟨n, rfl⟩ := Nat.exists_eq_succ_of_ne_zero (by omega : required ≠ 0)
  have h := responses_confirmations threshold spacing (n + 1) n s
  simp only [Nat.succ_eq_add_one] at *
  simp only [responses, observe, ↓reduceIte]
  omega

-- Between any two probes, every intervening observation consumes at most one
-- unit of cooldown. This holds for arbitrary verified inputs and state changes.
theorem cooldown_step (s : Monitor) (v : Bool) (t spacing r : Nat) :
    s.cooldown - 1 ≤ (observe s v t spacing r false).1.cooldown := by
  cases v <;> simp only [observe, Bool.false_eq_true, ↓reduceIte,
    Bool.true_eq_false, false_or]
  · split
    · rename_i h
      have hz := h.2.2
      omega
    · omega
  · simp

-- An arbitrary stream of observations; bypass is disabled for spacing.
def run (t spacing r : Nat) (input : Nat → Bool) : Nat → Monitor → Monitor
  | 0, s => s
  | n + 1, s => (observe (run t spacing r input n s) (input n) t spacing r).1

theorem cooldown_lower (t spacing r n : Nat) (input : Nat → Bool) (s : Monitor) :
    s.cooldown - n ≤ (run t spacing r input n s).cooldown := by
  induction n with
  | zero => simp [run]
  | succ n ih =>
    have h := cooldown_step (run t spacing r input n s) (input n) t spacing r
    simp only [run]
    omega

-- If a probe has just fired, no subsequent probe can fire before spacing
-- intervals have elapsed, even when verified and missed inputs alternate.
theorem probe_spacing (t spacing r n : Nat) (input : Nat → Bool) (s : Monitor)
    (hs : 0 < spacing) (reset : s.cooldown = spacing - 1)
    (early : n + 1 < spacing) :
    ¬ (observe (run t spacing r input n s) (input n) t spacing r false).2 := by
  intro hp
  have hz : (run t spacing r input n s).cooldown = 0 :=
    hp.2.2.resolve_left (by decide)
  have h := cooldown_lower t spacing r n input s
  omega

theorem probe_resets (s : Monitor) (v bypass : Bool) (t spacing r : Nat)
    (hp : (observe s v t spacing r bypass).2) :
    (observe s v t spacing r bypass).1.cooldown = spacing - 1 := by
  cases v <;> simp [observe] at hp ⊢
  rcases hp.2 with hb | hz <;> simp_all

-- Negative controls: a missed interval erases accumulated confirmations,
-- and verified evidence suppresses probing even with the bypass enabled.
theorem miss_resets_confirmations (s : Monitor) (t spacing r : Nat) :
    (observe s false t spacing r).1.confirmations = 0 := by
  rfl

theorem verified_no_probe (s : Monitor) (t spacing r : Nat) (bypass : Bool) :
    ¬ (observe s true t spacing r bypass).2 := by
  intro h
  exact Bool.noConfusion h.2.1

example : (observe ⟨0, 10, 0, True⟩ false 1 3 1 true).2 := by
  simp [observe]

end
end Diagnostic
end Recovery
