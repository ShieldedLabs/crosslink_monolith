import durability_unbounded

/-! Independent corollaries/witnesses for the pinned one-signer durability model.
No Rust refinement, storage implementation, quorum, or cryptography is imported.
The author module must first be compiled from source with trust level zero. -/
namespace Tenderlink.Durability.Review
noncomputable section
universe u
variable {V : Type u}

/-- An operational fence over exactly the two current slots, not ghost history.
When both slots are absent it does not even require equal frontiers. -/
theorem ready_iff_slots (s : State V) : ReadyToRetire s ↔
    ∀ k v, s.work.intent k = some v →
      s.work.pos = s.durable.pos ∧ s.durable.intent k = some v := by
  constructor
  · intro ready k v intent
    exact ready (rec s.work k v) ⟨rfl, intent⟩
  · intro slots a cur
    have h := slots a.kind a.val cur.2
    exact ⟨cur.1.trans h.1, h.2⟩

theorem empty_slots_allow_jump (s : State V) (r : Nat)
    (empty : ∀ k, s.work.intent k = none) (inc : s.work.pos.r < r) :
    Step s (retireRound s r) := by
  apply Step.roundJump s r inc
  intro a cur
  have impossible := cur.2
  rw [empty] at impossible
  cases impossible

/-- Explicit temporal strengthening: every earlier history member persists along
an arbitrary finite continuation. This is derived from Step, not an assumption. -/
theorem path_histories {s t : State V} (path : Path s t) :
    (∀ a, s.authority a → t.authority a) ∧
    (∀ a, s.signed a → t.signed a) ∧
    (∀ a, s.published a → t.published a) := by
  induction path with
  | refl => exact ⟨fun _ h => h, fun _ h => h, fun _ h => h⟩
  | next _ step ih =>
    have inc := step_history_monotone step
    exact ⟨fun a h => inc.1 a (ih.1 a h),
      fun a h => inc.2.1 a (ih.2.1 a h),
      fun a h => inc.2.2 a (ih.2.2 a h)⟩

/-- Later crash/retirement cannot let a published semantic choice be contradicted
by a later signature. Nil and nonnil are distinguished by Option equality. -/
theorem publication_vs_future_signature {s t : State V} {a b : Record V}
    (reach : Reachable s) (path : Path s t)
    (published : s.published a) (signed : t.signed b)
    (pos : a.pos = b.pos) (kind : a.kind = b.kind) : a.val = b.val := by
  have safe := reachable_safety (path.reachable reach)
  exact safe.signature_no_equivocation a b
    (safe.publications_signed a ((path_histories path).2.2 a published)) signed pos kind

/-- Coverage is deliberately height-scoped and permits a later-round different
value: this conclusion is not an agreement or polka theorem. -/
theorem published_future_lock {s t : State V} {a : Record V}
    (reach : Reachable s) (path : Path s t) (published : s.published a) :
    Covers t.durable a := by
  have safe := reachable_safety (path.reachable reach)
  exact safe.signatures_lock_preserved a
    (safe.publications_signed a ((path_histories path).2.2 a published))

/-- Every height, round, kind, and Option value can actually be signed AND
published. This includes nil even for an empty value type; no inhabitance,
finite domain, value inequality, or decidable-equality premise is needed. -/
theorem arbitrary_publication (h r : Nat) (k : Kind) (v : Option V) :
    ∃ s : State V, Reachable s ∧ s.signed ⟨⟨h,r⟩,k,v⟩ ∧
      s.published ⟨⟨h,r⟩,k,v⟩ ∧ s.durable.pos = ⟨h,r⟩ := by
  have hf := Witness.arbitrary_frontier (V := V) h r
  let p := prepare (Witness.atFrontier h r : State V) k v
  have hp : Reachable p := by
    apply Reachable.next hf.1
    apply Step.prepare
    · exact hf.2.2.2.1 _
    · intro x l _ _ hl
      rw [hf.2.2.2.2] at hl
      cases hl
  have intent : (checkpoint p).work.intent k = some v := by
    simp [p, checkpoint, prepare, putIntent]
  let signedState := materialize (checkpoint p) k v
  have hs : Reachable signedState := by
    apply Reachable.next (.next hp (.checkpoint _))
    exact Step.sign _ k v intent rfl intent rfl
  let a : Record V := ⟨⟨h,r⟩,k,v⟩
  have pos : (checkpoint p).work.pos = ⟨h,r⟩ := hf.2.1
  have own : Own signedState.work a := by
    constructor
    · exact ⟨pos.symm, intent⟩
    · simp [signedState, materialize, putOwn, a]
  refine ⟨publish (checkpoint signedState) a, ?_, ?_, Or.inr rfl, pos⟩
  · exact .next (.next hs (.checkpoint _)) (.publish _ a own own)
  · right
    simp only [a, rec, pos]

/-- A genuinely signed choice permits volatile retirement even before its own
bit is durable; crashing may restore the old round and erase only that bit.
It cannot erase the semantic signature or its durable authorization. -/
theorem signed_volatile_retirement_rollback (x : V) :
    let s := retireRound (Witness.signedOnce x) 7
    Reachable s ∧ Reachable (crash s) ∧
    s.work.pos = ⟨0,7⟩ ∧ (crash s).work.pos = ⟨0,0⟩ ∧
    (crash s).work.own .pc = false ∧
    (crash s).signed ⟨⟨0,0⟩,.pc,some x⟩ ∧
    (crash s).authority ⟨⟨0,0⟩,.pc,some x⟩ := by
  have ready : ReadyToRetire (Witness.signedOnce x) := by
    intro a cur
    exact cur
  have reach : Reachable (retireRound (Witness.signedOnce x) 7) :=
    .next (Witness.signed_reachable x) (.roundJump _ 7 (by change 0 < 7; decide) ready)
  exact ⟨reach, .next reach (.crash _), rfl, rfl, rfl, Or.inr rfl,
    Or.inr ⟨rfl,rfl⟩⟩

/-- The author's pure unfenced expression is provably unreachable under Step.
The defect belongs to the omitted fence in the toy expression, not to Rust. -/
theorem unfenced_expression_unreachable (x : V) :
    ¬ Reachable (checkpoint (retireRound (Witness.prepared x))) := by
  intro reach
  have bad := Witness.unfenced_loses_origin x
  exact bad.2.1 ((reachable_safety reach).durable_lock_origin _ bad.1)

#print axioms ready_iff_slots
#print axioms empty_slots_allow_jump
#print axioms path_histories
#print axioms publication_vs_future_signature
#print axioms published_future_lock
#print axioms arbitrary_publication
#print axioms signed_volatile_retirement_rollback
#print axioms unfenced_expression_unreachable
end
end Tenderlink.Durability.Review
