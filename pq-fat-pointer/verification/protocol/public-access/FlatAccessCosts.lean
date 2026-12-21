module

public import FlatAccessProof

/-!
# M3-08. What a successful public reader must do

These are necessary conditions on the two-method model. They are not a
lower bound for all representations, nor a statement about hash hardness.
-/

@[expose] public section
namespace FlatAccess
open FlatSpec FlatContract FlatProtocol FlatRelay
open scoped ENNReal

/-- The 206 bytes repeated by the disclosed format omit only the root. -/
theorem with_root (s : Statement) (root : Digest) :
    ({s with rosterRoot := root} : Statement).encode = s.encode.take 206 ++ root.val := by
  rw [statement_bytes, statement_bytes]
  let head := (voteWire s.vote).val ++ (littleEndian 2 s.seats.val ++ s.bitmap.val)
  have n : head.length = 206 := by simp [head, (voteWire s.vote).property, s.bitmap.property]
  have kept := List.take_left (l₁ := head) (l₂ := s.rosterRoot.val)
  rw [n] at kept
  simp only [head, List.append_assoc] at kept
  rw [kept]
  simp only [List.append_assoc]

/-- A valid disclosed batch fixes one public statement. The converse
    (uniqueness of a batch given the public statement) is not assumed.
    The root follows by applying the same digest to identical rows. -/
theorem statement_of_reply {a b : Bytes} {reply : Reply}
    (x : ValidReply a reply) (y : ValidReply b reply) : a = b := by
  obtain ⟨xs, rfl, left⟩ := x
  obtain ⟨ys, eq, right⟩ := y
  obtain rfl := Option.some.inj eq
  obtain ⟨s, w, rfl, rfl, ok₁⟩ := (Disclosed.check_iff ..).mp left
  obtain ⟨t, u, rfl, same, ok₂⟩ := (Disclosed.check_iff ..).mp right
  have start (z : Statement) (v : Witness z) :
      ((Disclosed.batch z).encode v).take 206 = z.encode.take 206 := by
    rw [Disclosed.batch_bytes, Disclosed.header, List.append_assoc]
    have h : (z.encode.take 206).length = 206 := by simp
    have cut (rest : Bytes) := List.take_left (l₁ := z.encode.take 206) (l₂ := rest)
    simp only [h] at cut
    exact cut _
  have common := (start s w).symm.trans
    ((congrArg (List.take 206) same).trans (start t u))
  have fields : ({s with rosterRoot := t.rosterRoot} : Statement) = t := by
    apply Statement.encode_injective
    rw [with_root, common]
    exact (with_root t t.rosterRoot).symm
  rcases s with ⟨v, n, bitmap, root⟩
  rcases t with ⟨v', n', bitmap', root'⟩
  cases fields
  have heads : Disclosed.header ⟨v, n, bitmap, root⟩ =
               Disclosed.header ⟨v, n, bitmap, root'⟩ := by
    unfold Disclosed.header
    rw [common]
  let z : Statement := ⟨v, n, bitmap, root⟩
  let z' : Statement := ⟨v, n, bitmap, root'⟩
  let code := Disclosed.row.vector n.val
  change Disclosed.header z ++ code.encode (Disclosed.rows z w) =
    Disclosed.header z' ++ code.encode (Disclosed.rows z' u) at same
  rw [show Disclosed.header z = Disclosed.header z' from heads] at same
  have rows := List.append_cancel_left same
  have sameRows : Disclosed.rows z w = Disclosed.rows z' u := by
    have parsed := (code.complete_iff _ _).mpr rows
    exact Option.some.inj (((code.complete_iff _ _).mpr rfl).symm.trans parsed)
  have sameRoster : w.roster = u.roster := by
    exact funext fun i => congrArg Prod.fst (congrFun sameRows i)
  have roots : root = root' := ok₁.commitment.symm.trans
    ((congrArg rosterDigest sameRoster).trans ok₂.commitment)
  rw [roots]

variable {m : Model} (L : Local m)

/-- The probability of any set of answers emitted before seeing a public
    response is independent of which public input the server holds. -/
theorem before_read (e : L.Code) (a b : Server) (event : Reply → Prop) :
    (run L e a).toOuterMeasure {x | x.calls = 0 ∧ event x.answer} =
    (run L e b).toOuterMeasure {x | x.calls = 0 ∧ event x.answer} := by
  simp only [run, PMF.toOuterMeasure_map_apply]
  cases L.fuel e with
  | zero => rfl
  | succ n =>
    rw [walk, walk, PMF.toOuterMeasure_bind_apply, PMF.toOuterMeasure_bind_apply]
    apply tsum_congr
    rintro ⟨action, cost⟩
    cases action with
    | done => rfl
    | ask q s =>
      have empty : (prepend cost) ⁻¹' {x | x.calls = 0 ∧ event x.answer} = ∅ := by
        apply Set.eq_empty_of_forall_notMem
        intro x h
        exact Nat.succ_ne_zero _ h.1
      simp only [PMF.toOuterMeasure_map_apply]
      change _ * PMF.toOuterMeasure _ ((prepend cost) ⁻¹' {x | x.calls = 0 ∧ event x.answer}) =
        _ * PMF.toOuterMeasure _ ((prepend cost) ⁻¹' {x | x.calls = 0 ∧ event x.answer})
      rw [empty, MeasureTheory.measure_empty, MeasureTheory.measure_empty]

variable {ε η δ : ℝ≥0∞} {r t : Request}

/-- A successful full execution must *usually* ask at least one question.
    No statement is made about how it uses the response. No independence
    between answer quality, cost, and number of calls is needed. -/
theorem read_or_fail (e : L.Code) (distinct : r.statement ≠ t.statement)
    (left : ((run L e (fromBytes r)).map Outcome.answer).toOuterMeasure
      {a | ¬ ValidReply r.statement a} ≤ ε)
    (right : ((run L e (fromBytes t)).map Outcome.answer).toOuterMeasure
      {a | ¬ ValidReply t.statement a} ≤ η) :
    (run L e (fromBytes r)).toOuterMeasure
      {x | ¬ ValidReply r.statement x.answer ∨ x.calls = 0} ≤ ε + η := by
  rw [PMF.toOuterMeasure_map_apply] at left right
  let μ := (run L e (fromBytes r)).toOuterMeasure
  let bad := {x : Outcome | ¬ ValidReply r.statement x.answer}
  let early := {x : Outcome | x.calls = 0 ∧ ValidReply r.statement x.answer}
  have bound : μ early ≤ η := by
    unfold μ early
    rw [before_read L e _ (fromBytes t) (ValidReply r.statement)]
    apply le_trans _ right
    apply (run L e (fromBytes t)).toOuterMeasure.mono
    intro x h
    exact fun accepted => distinct (statement_of_reply h.2 accepted)
  apply le_trans (μ.mono (s₂ := bad ∪ early) ?_)
  · exact (MeasureTheory.measure_union_le (μ := μ) _ _).trans (add_le_add left bound)
  · intro x h
    by_cases valid : ValidReply r.statement x.answer
    · exact Or.inr ⟨Or.resolve_left h (not_not.mpr valid), valid⟩
    · exact Or.inl valid

theorem success_path (e : L.Code)
    (bound : (run L e (fromBytes r)).toOuterMeasure
      {x | ¬ ValidReply r.statement x.answer ∨ x.calls = 0} < 1) :
    ∃ x ∈ (run L e (fromBytes r)).support,
      ValidReply r.statement x.answer ∧ 1 ≤ x.calls ∧ x.calls < L.fuel e := by
  by_contra absent
  apply bound.ne
  apply (PMF.toOuterMeasure_apply_eq_one_iff ..).mpr
  intro x seen
  by_cases valid : ValidReply r.statement x.answer
  · by_cases zero : x.calls = 0
    · exact Or.inr zero
    obtain ⟨limit, _, timeout⟩ := run_bound L e _ seen
    have enough : x.calls ≠ L.fuel e := by
      intro exhausted
      obtain ⟨bytes, ok, _⟩ := valid
      cases (timeout exhausted).symm.trans ok
    exact False.elim (absent ⟨x, seen, valid, by omega, by omega⟩)
  · exact Or.inl valid

def Full (r : Request) : Prop :=
  ∃ s : Statement, r.statement = s.encode ∧ s.seats.val = 1024 ∧ s.signers.card = 1024

theorem full_frame (full : Full r) (ok : Accepts candidate cfg r) :
    135180 ≤ r.proof.length := by
  obtain ⟨s, st, n, k⟩ := full
  obtain ⟨o, ⟨_, stmt, _, b, wire, tail, body, _⟩, _⟩ := (accepted_view ok).exists
  have eq := Statement.encode_injective (st.symm.trans stmt)
  subst s
  rw [wire, frame_size, ← b.2.property, body, List.length_append, List.length_append,
    roster_length, o.2.hints.property, k, n]
  omega

theorem full_width (full : Full r) {x : Reply} (ok : ValidReply r.statement x) :
    width x = 6886614 := by
  obtain ⟨s, st, n, k⟩ := full
  rw [st] at ok
  obtain ⟨bs, rfl, len⟩ := full_reply n k ok
  exact len

/-- Returning any string no longer than the *entire* input cannot work on
    a full certificate. This argument does not cover expansion or decoding. -/
theorem short_reply (full : Full r) (size : FitsPrior r) {x : Reply}
    (short : width x ≤ r.statement.length + r.proof.length) :
    ¬ ValidReply r.statement x := by
  intro ok
  have len := full_width full ok
  unfold FitsPrior at size
  omega

/-- When failure or making no call has probability below one, there is a
    supported path paying for the entire reply and at least one request.
    The numbers are *steps in this model*, not CPU cycles or a RAM bound. -/
theorem full_cost (e : Program L) (fee : Setup) (cap : Cost)
    (full : Full r) (ok : Accepts candidate cfg r)
    (paid : (plus (bill r) (plus (fee r) (e.limit r))).fits cap)
    (bound : (run L e.code (fromBytes r)).toOuterMeasure
      {x | ¬ ValidReply r.statement x.answer ∨ x.calls = 0} < 1) :
    2 ≤ L.fuel e.code ∧
    6886855 + r.proof.length + (L.boot e.code).2.steps + (fee r).steps ≤ cap.steps ∧
    7022035 + (L.boot e.code).2.steps + (fee r).steps ≤ cap.steps := by
  obtain ⟨x, seen, valid, asked, enough⟩ := success_path L _ bound
  have small := full_frame full ok
  have init := ok.2.1
  have work := (run_bound L _ _ seen).2.1
  have covered := (e.paid r x seen).1
  have joint := paid.1
  rw [full_width full valid] at work
  simp only [bill, copyCost, plus] at joint
  omega

/-- A case of the main diagnostic that does not require a proof of
    completeness. It suffices to exhibit two different issued statements. -/
theorem issued_pair {B : Budget m} (fee : Setup)
    (strong : KnowledgeSoundness (recorded L fee (priorIssue candidate cfg)) B .strict ε δ)
    (copies : (copyCost 1048814).fits B.adversary)
    (different : ∃ a b, Issuable candidate cfg a ∧ Issuable candidate cfg b ∧
      a.statement ≠ b.statement) (small : ε + ε < 1) :
    ∃ e : Program L, ∀ r, Issuable candidate cfg r →
      (run L e.code (fromBytes r)).toOuterMeasure
        {x | ¬ ValidReply r.statement x.answer ∨ x.calls = 0} ≤ ε + ε ∧
      (Full r →
        2 ≤ L.fuel e.code ∧
        6886855 + r.proof.length + (L.boot e.code).2.steps + (fee r).steps ≤ B.extractor.steps ∧
        7022035 + (L.boot e.code).2.steps + (fee r).steps ≤ B.extractor.steps) := by
  obtain ⟨e, works⟩ := issued_necessary L fee strong
  have accepts₀ (z : Request) (issued : Issuable candidate cfg z) : Accepts candidate cfg z := by
    obtain ⟨_, _, _, _, _, ok⟩ := issued
    exact ok
  have all := fun z issued => works z issued
    (fits_trans (fits_max (prior_size candidate_format (accepts₀ z issued))) copies)
  obtain ⟨a, b, ia, ib, ne⟩ := different
  refine ⟨e, ?_⟩
  intro x ix
  have other : ∃ y, Issuable candidate cfg y ∧ x.statement ≠ y.statement := by
    by_cases eq : x.statement = a.statement
    · exact ⟨b, ib, eq ▸ ne⟩
    · exact ⟨a, ia, eq⟩
  obtain ⟨y, iy, diff⟩ := other
  have result := read_or_fail L e.code diff (all x ix).2 (all y iy).2
  exact ⟨result, fun full => full_cost L e fee _ full (accepts₀ x ix) (all x ix).1
    (lt_of_le_of_lt result small)⟩

/-- Two different *full* votes are already available under the proposed
    completeness assumption. Their chain origin is outside this experiment.
    No assumption that the two proof lengths differ is needed. -/
theorem full_pair (complete : Complete candidate cfg 0) :
    ∃ a b, Issuable candidate cfg a ∧ Issuable candidate cfg b ∧
       a.statement ≠ b.statement ∧ Full a ∧ Full b := by
  have make (v : Vote) (ok : v.wellFormed) :
      ∃ r, Issuable candidate cfg r ∧ Full r ∧ ∃ s : Statement, r.statement = s.encode ∧
        s.vote = v := by
    obtain ⟨s, w, vote, size, count, valid⟩ := valid_for_size v ok 1024 (by decide) le_rfl
    obtain ⟨p, made, accepted⟩ := complete.generates candidate cfg valid
    exact ⟨⟨s.encode, p⟩, ⟨s, w, rfl, valid, made, accepted⟩,
      ⟨s, rfl, size, count⟩, s, rfl, vote⟩
  let first : Vote := ⟨padding, padding, 1, ⟨2^31, by decide⟩⟩
  let second : Vote := ⟨padding, padding, 2, ⟨2^31, by decide⟩⟩
  obtain ⟨a, ia, fa, s, sa, va⟩ := make first (by unfold Vote.wellFormed; subst first; decide)
  obtain ⟨b, ib, fb, t, sb, vb⟩ := make second (by unfold Vote.wellFormed; subst second; decide)
  refine ⟨a, b, ia, ib, ?_, fa, fb⟩
  intro eq
  have st := Statement.encode_injective (sa.symm.trans (eq.trans sb))
  have impossible : first.height.val = second.height.val :=
    congrArg (fun v => v.height.val) (va.symm.trans ((congrArg Statement.vote st).trans vb))
  exact (by decide : (1 : Nat) ≠ 2) impossible

/-- Combine the two open goals to get a necessary step allowance
    for this representation. All baseline charges and fees are nonnegative. -/
theorem joint_floor {B : Budget m} (fee : Setup)
    (strong : KnowledgeSoundness (recorded L fee (priorIssue candidate cfg)) B .strict ε δ)
    (copies : (copyCost 1048814).fits B.adversary)
    (complete : Complete candidate cfg 0) (small : ε + ε < 1) :
    7022035 ≤ B.extractor.steps := by
  obtain ⟨a, b, ia, ib, ne, fa, _⟩ := full_pair complete
  obtain ⟨e, all⟩ := issued_pair L fee strong copies ⟨a, b, ia, ib, ne⟩ small
  have bound := ((all a ia).2 fa).2.2
  omega

end FlatAccess
