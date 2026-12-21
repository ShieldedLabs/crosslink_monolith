module

public import FlatService

/-!
# M3-08. Causal interaction with the proving service

The client picks its next move from its state. A call receives exactly one
answer from the configured generator and can branch on failure. An inbox
item can be an arbitrary pre-existing pair. A submission may be computed
locally without calling the service. Only declared classical observations
are released. The full event type is used for proofs, never as the input
type of an extractor.
-/

@[expose] public section
namespace FlatOrigin
open FlatSpec FlatContract FlatRelay

/-- The public sequence is the experiment's sequence of measured answers
    and submissions. It is not a history supplied to a network verifier. -/
inductive Public where
  | received (answer : Option Request)
  | submitted (x : Submission)

/-- The additional classical argument is present only after a successful
    application check at the managed boundary. -/
structure Notice where
  message : Public
  signed : Option Input

/-- Full accounting record for the mathematical proof only. -/
inductive Event where
  | call (route : Route) (input : Input) (answer : Option Request)
  | imported (r : Request)
  | send (x : Submission)

def observe : Event → Notice
  | .call route b answer => ⟨.received answer, capture route b⟩
  | .imported r => ⟨.received (some r), none⟩
  | .send x => ⟨.submitted x, none⟩

theorem hidden (b : Input) (r : Request) :
    observe (.call .outside b (some r)) = observe (.imported r) := rfl

theorem receipt (v : Event) (b : Input) :
    (observe v).signed = some b ↔ b.valid = true ∧
      ∃ answer, v = .call .managed b answer := by
  cases v with
  | send | imported => simp [observe]
  | call route input answer =>
    simp only [observe, capture_iff, Event.call.injEq]
    exact ⟨fun ⟨rm, eq, good⟩ => ⟨good, _, rm, eq, rfl⟩,
      fun ⟨good, _, rm, eq, _⟩ => ⟨rm, eq, good⟩⟩

inductive Move (X : Type) where
  | request (route : Route) (input : Input) (next : Option Request → X)
  | receive (r : Request) (next : X)
  | publish (x : Submission) (next : X)

variable {X Y Z : Type} (S : System) (c : Config)

/-- The uninstrumented experiment makes no journal entries and has no
    branch on which process owns the prover. -/
noncomputable def bare : Move X → PMF (Public × X)
  | .request _ b next => (issue S c b).map fun a => (.received a, next a)
  | .receive r next => PMF.pure (.received (some r), next)
  | .publish x next => PMF.pure (.submitted x, next)

noncomputable def step : Move X → PMF (Event × X)
  | .request route b next => (issue S c b).map fun a => (.call route b a, next a)
  | .receive r next => PMF.pure (.imported r, next)
  | .publish x next => PMF.pure (.send x, next)

def publicEvent (v : Event) : Public := (observe v).message

def relabel (f : Y → Z) (pair : Y × X) : Z × X := (f pair.1, pair.2)

theorem erase_step (move : Move X) :
    (step S c move).map (relabel publicEvent) = bare S c move := by
  cases move <;> simp only [step, bare, PMF.pure_map, PMF.map_comp] <;> rfl

/-- An honest result in a proof record must actually be possible on its
    own call. Imported pairs and local submissions have no such guarantee. -/
def Real : Event → Prop
  | .call _ b answer => answer ∈ (issue S c b).support
  | _ => True

theorem step_real (move : Move X) (z : Event × X) (seen : z ∈ (step S c move).support) :
    Real S c z.1 := by
  cases move with
  | request =>
    obtain ⟨a, made, rfl⟩ := (PMF.mem_support_map_iff ..).mp seen
    exact made
  | receive | publish =>
    have eq := (PMF.mem_support_pure_iff ..).mp seen
    subst z
    trivial

/-- The current transition sees neither the remaining horizon nor the
    recorder. Termination can be represented by padding with public events. -/
noncomputable def paths (transition : X → PMF (Y × X)) : Nat → X → PMF (List Y)
  | 0, _ => PMF.pure []
  | n+1, x => (transition x).bind fun pair =>
      (paths transition n pair.2).map (List.cons pair.1)

theorem paths_map (t : X → PMF (Y × X)) (u : X → PMF (Z × X)) (f : Y → Z)
    (same : ∀ x, (t x).map (relabel f) = u x) (n : Nat) (x : X) :
    (paths t n x).map (List.map f) = paths u n x := by
  induction n generalizing x with
  | zero => simp only [paths, PMF.pure_map, List.map_nil]
  | succ n ih =>
    rw [paths, paths, PMF.map_bind, ← same, PMF.bind_map]
    congr 1
    funext v
    simp only [Function.comp_apply, relabel, ← ih v.2, PMF.map_comp]
    rfl

/-- Running longer does not alter the distribution of any earlier prefix. -/
theorem paths_take (t : X → PMF (Y × X)) (k n : Nat) (le : k ≤ n) (x : X) :
    (paths t n x).map (List.take k) = paths t k x := by
  induction k generalizing n x with
  | zero =>
    rw [paths, show List.take (α := Y) 0 = Function.const _ [] by funext v; simp, PMF.map_const]
  | succ k ih =>
    cases n with
    | zero => omega
    | succ n =>
      rw [paths, paths, PMF.map_bind]
      congr 1
      funext v
      rw [← ih n (by omega) v.2, PMF.map_comp, PMF.map_comp]
      rfl

theorem paths_support (t : X → PMF (Y × X)) (p : Y → Prop)
    (trueAt : ∀ x v, v ∈ (t x).support → p v.1) (n : Nat) (x : X) (xs : List Y)
    (seen : xs ∈ (paths t n x).support) : xs.length = n ∧ ∀ v ∈ xs, p v := by
  induction n generalizing x xs with
  | zero =>
    have eq : xs = [] := (PMF.mem_support_pure_iff ..).mp seen
    simp [eq]
  | succ n ih =>
    rw [paths] at seen
    obtain ⟨pair, taken, later⟩ := (PMF.mem_support_bind_iff ..).mp seen
    obtain ⟨ys, trace, rfl⟩ := (PMF.mem_support_map_iff ..).mp later
    obtain ⟨len, all⟩ := ih pair.2 ys trace
    exact ⟨by simp [len], fun v mem => (List.mem_cons.mp mem).elim
      (fun eq => eq.symm ▸ trueAt x pair taken) (all v)⟩

/-- State may include the client's auxiliary information. It is never
    passed as such to the recorder. The concrete law and its classical
    or quantum realisation remain obligations of an instantiation. -/
structure Client (m : Model) where
  Code : Type
  Aux : Type
  State : Type
  start : Code → Aux → State
  act : Code → State → PMF (Move State)

variable {m : Model} (C : Client m)

noncomputable def history (a : C.Code) (z : C.Aux) (n : Nat) :=
  paths (fun x => (C.act a x).bind (step S c)) n (C.start a z)

noncomputable def plain (a : C.Code) (z : C.Aux) (n : Nat) :=
  paths (fun x => (C.act a x).bind (bare S c)) n (C.start a z)

/-- Exact equality for the complete public sequence, including failures
    and any later adaptive choices. No selected event is conditioned on. -/
theorem erase_history (a : C.Code) (z : C.Aux) (n : Nat) :
    (history S c C a z n).map (List.map publicEvent) = plain S c C a z n := by
  apply paths_map
  intro x
  simp only [PMF.map_bind, erase_step]

theorem history_take (a : C.Code) (z : C.Aux) {k n : Nat} (le : k ≤ n) :
    (history S c C a z n).map (List.take k) = history S c C a z k :=
  paths_take _ k n le _

theorem history_real (a : C.Code) (z : C.Aux) (n : Nat) {log : List Event}
    (seen : log ∈ (history S c C a z n).support) :
    log.length = n ∧ ∀ v ∈ log, Real S c v := by
  refine paths_support _ (Real S c) ?_ _ _ _ seen
  intro x v mem
  obtain ⟨mv, _, used⟩ := (PMF.mem_support_bind_iff ..).mp mem
  exact step_real S c mv v used

theorem issued_on_call (a : C.Code) (z : C.Aux) (n : Nat) {log : List Event}
    (seen : log ∈ (history S c C a z n).support) {mode : Route} {b : Input} {r : Request}
    (called : Event.call mode b (some r) ∈ log) (ok : Accepts S c r) :
    Issuable S c r ∧ r.statement = b.statement ∧ b.valid = true := by
  have made : some r ∈ (issue S c b).support :=
    (history_real S c C a z n seen).2 _ called
  obtain ⟨valid, st, good⟩ := produced made
  exact ⟨good ok, st, valid⟩

end FlatOrigin
