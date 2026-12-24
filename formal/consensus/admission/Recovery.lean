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

end Recovery
