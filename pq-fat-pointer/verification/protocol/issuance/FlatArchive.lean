module

public import FlatSchedule

/-!
# M3-08. Using a witnessed statement, independently of the proof bytes

The M2 opening predicate binds the statement, including its bitmap and
roster commitment. A checked signed input can open another certificate
for that exact statement. This does not classify the later proof as
issued, or dispense with verifying it. A separate cache applies to each
system and caller-pinned configuration.
-/

@[expose] public section
namespace FlatOrigin
open FlatSpec FlatContract FlatRelay

def entries (xs : List Notice) : List Input := xs.filterMap Notice.signed

def find (xs : List Notice) (st : Bytes) : Option Input :=
  (entries xs).find? fun b => decide (b.statement = st)

def saved (xs : List Notice) (st : Bytes) : Reply :=
  (find xs st).map Input.batch

/-- An actual earlier, valid input to the managed service. The answer
    can be failure. This condition deliberately says nothing about who
    produced the submitted certificate. -/
def Covered (past : List Event) (st : Bytes) : Prop :=
  ∃ b answer, Event.call .managed b answer ∈ past ∧ b.valid = true ∧ b.statement = st

theorem entry_iff (xs : List Event) (b : Input) :
    b ∈ entries (xs.map observe) ↔
    b.valid = true ∧ ∃ answer, Event.call .managed b answer ∈ xs := by
  simp only [entries, List.mem_filterMap, List.mem_map]
  constructor
  · rintro ⟨_, ⟨v, mem, rfl⟩, hit⟩
    obtain ⟨valid, out, rfl⟩ := (receipt ..).mp hit
    exact ⟨valid, out, mem⟩
  · rintro ⟨valid, answer, mem⟩
    exact ⟨_, ⟨_, mem, rfl⟩, (receipt ..).mpr ⟨valid, answer, rfl⟩⟩

theorem hit {xs : List Notice} {st : Bytes} {b : Input} (h : find xs st = some b) :
    b ∈ entries xs ∧ b.statement = st :=
  ⟨List.mem_of_find?_eq_some h,
   of_decide_eq_true (List.find?_some (p := fun b : Input => decide (b.statement = st))
     (l := entries xs) h)⟩

theorem miss_iff (xs : List Event) (st : Bytes) :
    saved (xs.map observe) st = none ↔ ¬ Covered xs st := by
  simp only [saved, Option.map_eq_none_iff, find, List.find?_eq_none, decide_eq_true_eq]
  constructor
  · rintro absent ⟨b, answer, mem, valid, same⟩
    exact absent b ((entry_iff ..).mpr ⟨valid, answer, mem⟩) same
  · intro absent b mem same
    obtain ⟨valid, answer, prior⟩ := (entry_iff ..).mp mem
    exact absent ⟨b, answer, prior, valid, same⟩

theorem hit_valid {xs : List Event} {st raw : Bytes}
    (ok : saved (xs.map observe) st = some raw) :
    ValidReply st (some raw) := by
  obtain ⟨b, checked, rfl⟩ := Option.map_eq_some_iff.mp ok
  obtain ⟨mem, same⟩ := hit checked
  rw [← same]
  exact valid_reply ((entry_iff ..).mp mem).1

theorem reuse (xs : List Event) (r : Request) :
    Opens r.statement (readReply r.statement (saved (xs.map observe) r.statement)) ↔
      Covered xs r.statement := by
  rw [FlatRelay.read_iff, ← not_not (a := Covered xs r.statement), ← miss_iff]
  cases h : saved (xs.map observe) r.statement with
  | none => simp [ValidReply]
  | some raw => exact iff_of_true (hit_valid h) (by simp)

/-- The receipt may supply a witness even for another proof of the same
    statement. There is no inference of a second issuance or acceptance. -/
theorem earlier_input {past : List Event} {b : Input} {answer : Option Request}
    (seen : Event.call .managed b answer ∈ past) (valid : b.valid = true) (r : Request)
    (same : r.statement = b.statement) :
    Opens r.statement (readReply r.statement (saved (past.map observe) r.statement)) :=
  (reuse ..).mpr ⟨b, answer, seen, valid, same.symm⟩

/-- Only publicly received certificates, opaque invocations and
    submissions never supply a signed input to this cache. -/
theorem outside_only (past : List Event)
    (outside : ∀ b answer, Event.call .managed b answer ∉ past) :
    entries (past.map observe) = [] := by
  apply List.eq_nil_iff_forall_not_mem.mpr
  intro b mem
  obtain ⟨_, answer, h⟩ := (entry_iff ..).mp mem
  exact outside b answer h

/-- Retain the first valid input at this key. Later successes, failures
    and repeats cannot overwrite an existing answer. -/
theorem stable (xs ys : List Notice) {st raw : Bytes}
    (ok : saved xs st = some raw) : saved (xs ++ ys) st = some raw := by
  obtain ⟨b, first, rfl⟩ := Option.map_eq_some_iff.mp ok
  unfold find entries at first
  simp only [saved, find, entries, List.filterMap_append, List.find?_append, first]
  rfl

def Input.bytes (b : Input) : Nat := b.statement.length + b.batch.length

def retained (xs : List Notice) : Nat := ((entries xs).map Input.bytes).sum

/-- The actual bytes of this particular storage policy, before metadata.
    No proof bytes are needed as keys. Duplicates are charged in full. -/
theorem input_cost {b : Input} (ok : b.valid = true) :
    b.bytes ≤ 6886852 ∧ ∀ s : Statement, b.statement = s.encode →
      s.seats.val = 1024 → s.signers.card = 1024 → b.bytes = 6886852 := by
  obtain ⟨s, w, st, raw, valid⟩ := (Disclosed.check_iff ..).mp ok
  have max := Disclosed.batch_max s w valid
  have len := Disclosed.batch_length s w valid
  rw [Input.bytes, st, raw, Statement.encode_length]
  refine ⟨by omega, ?_⟩
  intro t same n k
  have eq := Statement.encode_injective same
  subst t
  omega

theorem archive_cap (xs : List Event) : retained (xs.map observe) ≤ xs.length * 6886852 := by
  have valid (b : Input) (mem : b ∈ entries (xs.map observe)) : b.bytes ≤ 6886852 :=
    (input_cost ((entry_iff ..).mp mem).1).1
  let inputs := entries (xs.map observe)
  have n : inputs.length ≤ xs.length := by
    simpa only [inputs, entries, List.length_map] using
      (List.length_filterMap_le Notice.signed (xs.map observe))
  have bound (ys : List Input) (h : ∀ b ∈ ys, b.bytes ≤ 6886852) :
      (ys.map Input.bytes).sum ≤ ys.length * 6886852 := by
    induction ys with
    | nil => simp
    | cons b ys ih =>
      have first := h b (by simp)
      have tail := ih fun a ha => h a (by simp [ha])
      simp only [List.map_cons, List.sum_cons, List.length_cons, Nat.succ_mul]
      omega
  exact le_trans (bound inputs valid) (Nat.mul_le_mul_right _ n)

theorem retained_input {xs : List Event} {b : Input} {answer : Option Request}
    (seen : Event.call .managed b answer ∈ xs) (ok : b.valid = true) :
    b.bytes ≤ retained (xs.map observe) := by
  have mem := (entry_iff xs b).mpr ⟨ok, answer, seen⟩
  exact List.single_le_sum (fun x _ => Nat.zero_le x) _ (List.mem_map_of_mem mem)

end FlatOrigin
