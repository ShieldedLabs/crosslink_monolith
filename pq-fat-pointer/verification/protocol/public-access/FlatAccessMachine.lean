module

public import FlatPublicView
public import FlatAdvice

/-!
# M3-08. Repeated access to a public relay

One local controller chooses its calls adaptively. Every interaction is
classical. At each call the controller sees only its local state and the
last return value. The two methods expose the fixed byte pair and its
public verifier view. Neither method contacts the issuer or a signer.

The law for local execution and its charges must come from a justified
implementation. This file proves simulation at the interface, including
the cost of all local moves, a finite call limit and byte output. It does
not derive an efficiency claim from an arbitrary Lean function.
-/

@[expose] public section
namespace FlatAccess
open FlatSpec FlatContract FlatProtocol FlatRelay

inductive Query where
  | forward
  | verifier

inductive Response where
  | bytes (r : Request)
  | trace (view : Option Observation)

abbrev Server := Query → Response

/-- Only the public computation is needed to initialise the service. The
    view may be stored once, including the case of a failed projection. -/
def fromBytes (r : Request) : Server :=
  let v := inspect r
  fun q => match q with
    | .forward => .bytes r
    | .verifier => .trace v

/-- An independently supplied record must give the events of the specified
    verifier. It may report failure only if there is no matching record. -/
def Faithful (r : Request) : Option Observation → Prop
  | some o => Matches r o
  | none => ∀ o, ¬ Matches r o

theorem faithful_iff (r : Request) (v : Option Observation) :
    Faithful r v ↔ inspect r = v := by
  cases v with
  | some o => exact (inspect_iff ..).symm
  | none =>
    simp only [Faithful, ← inspect_iff]
    cases inspect r <;> simp

/-- The only public actions. A program can also return failure explicitly. -/
inductive Action (State : Type) where
  | ask (which : Query) (next : State)
  | done (reply : Reply)

/-- One named implementation family, fixed before the input. Each transition
    includes its local work. Only the measured classical interface is used.
    In the quantum case separate justification of physical realizability,
    retained state and associated resources is essential. -/
structure Local (model : Model) where
  Code : Type
  State : Type
  boot : Code → State × Cost
  fuel : Code → Nat
  step : Code → State → Option Response → PMF (Action State × Cost)

/-- An extra instruction for dispatch and one for each emitted payload byte.
    The controller must include all other costs, including working memory,
    coins, code-specific advice and the cost of presenting the reply. -/
def ticks (n : Nat) : Cost := ⟨n, 0, 0, 0, 0, 0, 0, 0, 0⟩

def width (answer : Reply) : Nat := (answer.getD []).length

structure Outcome where
  answer : Reply
  spent : Cost
  calls : Nat

def terminal (answer : Reply) (localWork : Cost) : Outcome :=
  ⟨answer, plus localWork (ticks (1 + width answer)), 0⟩

def prepend (work : Cost) (x : Outcome) : Outcome :=
  ⟨x.answer, plus (plus work (ticks 1)) x.spent, x.calls + 1⟩

variable {m : Model} (L : Local m)

/-- A fuel timeout returns failure with its cost. No probability mass is
    discarded. The controller learns no acceptance bit through this API. -/
noncomputable def walk (e : L.Code) (oracle : Server) :
    Nat → L.State → Option Response → PMF Outcome
  | 0, _, _ => PMF.pure (terminal none (ticks 0))
  | n+1, state, last => (L.step e state last).bind fun (action, work) =>
    match action with
    | .done reply => PMF.pure (terminal reply work)
    | .ask q s => (walk e oracle n s (some (oracle q))).map (prepend work)

noncomputable def run (e : L.Code) (oracle : Server) : PMF Outcome :=
  let init := L.boot e
  (walk L e oracle (L.fuel e) init.1 none).map
    fun y => {y with spent := plus init.2 y.spent}

/-- Explicit lower bounds in the chosen byte-output model. -/
theorem walk_bound (e : L.Code) (oracle : Server) (n : Nat) (state : L.State)
    (last : Option Response) (x : Outcome) (seen : x ∈ (walk L e oracle n state last).support) :
    x.calls ≤ n ∧ 1 + x.calls + width x.answer ≤ x.spent.steps ∧
      (x.calls = n → x.answer = none) := by
  induction n generalizing state last x with
  | zero =>
    rw [walk] at seen
    have eq := (PMF.mem_support_pure_iff ..).mp seen
    subst x
    simp [terminal, plus, ticks]
  | succ n ih =>
    rw [walk] at seen
    obtain ⟨⟨action, cost⟩, _, output⟩ := (PMF.mem_support_bind_iff ..).mp seen
    cases action with
    | done reply =>
      have eq : x = terminal reply cost := (PMF.mem_support_pure_iff ..).mp output
      subst x
      simp only [terminal, plus, ticks]
      omega
    | ask q s =>
      obtain ⟨y, emitted, rfl⟩ := (PMF.mem_support_map_iff ..).mp output
      obtain ⟨count, paid, exhausted⟩ := ih s (some (oracle q)) y emitted
      simp only [prepend, plus, ticks]
      exact ⟨by omega, by omega, fun h => exhausted (by omega)⟩

theorem run_bound (e : L.Code) (oracle : Server) {x : Outcome}
    (seen : x ∈ (run L e oracle).support) :
    x.calls ≤ L.fuel e ∧
    (L.boot e).2.steps + 1 + x.calls + width x.answer ≤ x.spent.steps ∧
    (x.calls = L.fuel e → x.answer = none) := by
  obtain ⟨y, emitted, rfl⟩ := (PMF.mem_support_map_iff ..).mp seen
  obtain ⟨count, paid, timeout⟩ := walk_bound L e oracle _ _ _ y emitted
  exact ⟨count, by simp only [plus]; omega, timeout⟩

/-- Bound every supported path of the given controller on every public
    input. The use of a budget declaration without this proof is insufficient. -/
structure Program where
  code : L.Code
  limit : Request → Cost
  paid : ∀ r, ∀ y ∈ (run L code (fromBytes r)).support, y.spent.fits (limit r)

/-- Additional charge to prepare the two public views. The party claiming
    efficient simulation still has to justify this function, including any
    preprocessing, hash operations and retained memory. -/
abbrev Setup := Request → Cost

noncomputable def compiled (setup : Setup) : Readers m where
  Code := Program L
  run e r := (run L e.code (fromBytes r)).map Outcome.answer
  cost e r := plus (setup r) (e.limit r)

/-- The second service may start with a recorded transcript. It cannot
    supply an unverified substitute or hide an existing public view. -/
def service (r : Request) (v : Option Observation) : Server
  | .forward => .bytes r
  | .verifier => .trace v

theorem compile_server {r : Request} {v : Option Observation} (ok : Faithful r v) :
    fromBytes r = service r v := by
  funext q
  cases q with
  | forward => rfl
  | verifier => exact congrArg Response.trace ((faithful_iff ..).mp ok)

/-- Equality of the entire measured law includes the call count and all
    path costs. There is no per-query error or independence hypothesis. -/
theorem compile_exact (e : L.Code) {r : Request} {v : Option Observation}
    (ok : Faithful r v) : run L e (fromBytes r) = run L e (service r v) :=
  congrArg (run L e) (compile_server ok)

theorem external_paid (e : Program L) {r : Request} {v : Option Observation}
    (ok : Faithful r v) {x : Outcome} (seen : x ∈ (run L e.code (service r v)).support) :
    x.spent.fits (e.limit r) := by
  rw [← compile_exact L e.code ok] at seen
  exact e.paid r x seen

end FlatAccess
