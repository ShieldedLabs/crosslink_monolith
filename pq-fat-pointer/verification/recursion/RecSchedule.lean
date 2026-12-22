module

public import RecReference
public import FlatPublic

/-!
# Public plan for a v3 parent

The caller chooses the rate and ordered statements. The number of
scalar slots is derived from the common stack dimension. The per-child
lane counts stay available even for a mixed-lane plan.
-/

@[expose] public section
namespace RecursiveV3.Schedule
open FlatSpec

def logCeil (n : Nat) : Nat := if n ≤ 1 then 0 else (n-1).log2 + 1

structure Stack where
  mu : Nat
  lanes : Nat
  deriving DecidableEq, Repr

def stack (signers : Nat) : Stack :=
  let active := signers * 561
  let blockLog := max 10 (logCeil active - 4)
  let width := 2 ^ blockLog
  let strips := 3 * ((active + width - 1) / width)
  let high := logCeil strips
  ⟨blockLog + 6 + high, strips * 2^(6-high)⟩

def count (s : Statement) := ((List.range 1024).filter s.selected).length
def dimension (s : Statement) := stack (count s)

/-- Six initial folds, then groups of four until at most five coordinates
remain. The final level carries no supplied scalar. -/
def slots (mu : Nat) := (mu - 8) / 4

def depth (rate mu level : Nat) := mu + rate - 6 - level

/-- Verifier query counts, indexed by profile and stack dimension. Compared
with all 60 results of the pinned Rust derive_config in the agreement run. -/
def counts : Nat → Nat → List Nat
  | 1, 16 => [223, 56, 30]
  | 1, 17 => [223, 56, 31]
  | 1, 18 => [223, 56, 32]
  | 1, 19 => [223, 56, 32]
  | 1, 20 => [223, 56, 32, 22]
  | 1, 21 => [223, 56, 32, 22]
  | 1, 22 => [224, 56, 32, 23]
  | 1, 23 => [224, 56, 32, 23]
  | 1, 24 => [224, 56, 32, 23, 17]
  | 1, 25 => [224, 56, 32, 23, 17]
  | 1, 26 => [224, 56, 32, 23, 18]
  | 1, 27 => [225, 56, 32, 23, 18]
  | 1, 28 => [225, 56, 32, 23, 18, 14]
  | 1, 29 => [225, 56, 32, 23, 18, 14]
  | 1, 30 => [226, 56, 32, 23, 18, 14]
  | 2, 16 => [112, 45, 27]
  | 2, 17 => [112, 45, 28]
  | 2, 18 => [112, 45, 28]
  | 2, 19 => [112, 45, 28]
  | 2, 20 => [112, 45, 28, 20]
  | 2, 21 => [112, 45, 28, 20]
  | 2, 22 => [112, 45, 28, 21]
  | 2, 23 => [112, 45, 28, 21]
  | 2, 24 => [112, 45, 28, 21, 16]
  | 2, 25 => [112, 45, 28, 21, 16]
  | 2, 26 => [112, 45, 28, 21, 16]
  | 2, 27 => [112, 45, 28, 21, 16]
  | 2, 28 => [112, 45, 28, 21, 16, 13]
  | 2, 29 => [113, 45, 28, 21, 16, 14]
  | 2, 30 => [113, 45, 28, 21, 17, 14]
  | 3, 16 => [75, 37, 24]
  | 3, 17 => [75, 37, 25]
  | 3, 18 => [75, 38, 25]
  | 3, 19 => [75, 38, 25]
  | 3, 20 => [75, 38, 25, 18]
  | 3, 21 => [75, 38, 25, 19]
  | 3, 22 => [75, 38, 25, 19]
  | 3, 23 => [75, 38, 25, 19]
  | 3, 24 => [75, 38, 25, 19, 15]
  | 3, 25 => [75, 38, 25, 19, 15]
  | 3, 26 => [75, 38, 25, 19, 15]
  | 3, 27 => [75, 38, 25, 19, 15]
  | 3, 28 => [75, 38, 25, 19, 15, 13]
  | 3, 29 => [75, 38, 25, 19, 15, 13]
  | 3, 30 => [75, 38, 25, 19, 16, 13]
  | 4, 16 => [56, 32, 22]
  | 4, 17 => [56, 32, 22]
  | 4, 18 => [56, 32, 23]
  | 4, 19 => [56, 32, 23]
  | 4, 20 => [56, 32, 23, 17]
  | 4, 21 => [56, 32, 23, 17]
  | 4, 22 => [56, 32, 23, 18]
  | 4, 23 => [56, 32, 23, 18]
  | 4, 24 => [56, 32, 23, 18, 14]
  | 4, 25 => [56, 32, 23, 18, 14]
  | 4, 26 => [56, 32, 23, 18, 14]
  | 4, 27 => [56, 32, 23, 18, 15]
  | 4, 28 => [56, 32, 23, 18, 15, 12]
  | 4, 29 => [57, 32, 23, 18, 15, 12]
  | 4, 30 => [57, 33, 23, 18, 15, 12]
  | _, _ => []

def Allowed (rate mu : Nat) : Prop :=
  1 ≤ rate ∧ rate ≤ 4 ∧ 16 ≤ mu ∧ mu ≤ 30

def FitsTable (rate mu : Nat) : Prop :=
  (counts rate mu).length = slots mu + 1 ∧
  (counts rate mu).sum ≤ 369 ∧
  0 < (counts rate mu).sum ∧ slots mu ≤ 5

set_option maxRecDepth 4096 in
set_option maxHeartbeats 1600000 in
private theorem table : ∀ r : Fin 4, ∀ d : Fin 15, FitsTable (r.val + 1) (d.val + 16) := by
  unfold FitsTable
  decide

theorem ladder {rate mu : Nat} (h : Allowed rate mu) : FitsTable rate mu := by
  unfold Allowed at h
  have a := table ⟨rate-1, by omega⟩ ⟨mu-16, by omega⟩
  simpa only [Nat.sub_add_cancel (show 1 ≤ rate by omega),
    Nat.sub_add_cancel (show 16 ≤ mu by omega)] using a

theorem depth_bound {rate mu : Nat} (h : Allowed rate mu) (level : Nat) :
    depth rate mu level ≤ 28 := by
  unfold Allowed at h
  unfold depth
  omega

/-- The plan is computed for this invocation. Reuse of a cached plan and
the native implementation's allocator have separate obligations. -/
def plan (rate : Nat) (ss : List Statement) : Option Nat :=
  let mu := (ss.head?.map fun s => (dimension s).mu).getD 0
  if (1 ≤ rate ∧ rate ≤ 4 ∧ 2 ≤ ss.length ∧ ss.length ≤ 8) ∧
      (16 ≤ mu ∧ mu ≤ 30) ∧
      ss.all (fun s => FlatContract.screen s && decide ((dimension s).mu = mu)) then
    some mu
  else none

theorem plan_iff (rate : Nat) (ss : List Statement) (mu : Nat) :
    plan rate ss = some mu ↔ Supported rate ss.length ∧ Allowed rate mu ∧
    (∀ s ∈ ss, FlatContract.screen s = true ∧ (dimension s).mu = mu) := by
  unfold Supported Allowed
  cases ss with
  | nil => simp [plan]
  | cons s rest =>
    simp only [plan, List.head?_cons, Option.map_some, Option.getD_some,
      List.all_eq_true, Bool.and_eq_true,
      decide_eq_true_eq, List.forall_mem_cons]
    grind

def parse (rate : Nat) (ss : List Statement) (wire : Bytes) : Option Envelope := do
  let mu ← plan rate ss
  Reader.read (slots mu) (sizes ss) wire

theorem parse_iff (rate : Nat) (ss : List Statement) (wire : Bytes) (e : Envelope) :
    parse rate ss wire = some e ↔
    ∃ mu, plan rate ss = some mu ∧ Framed (slots mu) (sizes ss) wire e := by
  simp [parse, Option.bind_eq_some_iff, Reader.read_iff]

theorem public_checks {rate : Nat} {ss : List Statement} {wire : Bytes} {e : Envelope}
    (h : parse rate ss wire = some e) :
    Supported rate ss.length ∧
    (∀ s ∈ ss, FlatContract.ValidHeader s ∧ s.signers.Nonempty) ∧
    e.parts.length = ss.length ∧ wire.length ≤ 9438192 := by
  obtain ⟨mu, planOk, frame⟩ := (parse_iff ..).mp h
  obtain ⟨valid, allowed, all⟩ := (plan_iff ..).mp planOk
  have arity : (sizes ss).length ≤ 8 := by simpa [sizes] using valid.2.2.2
  have n {first ns rs ps} (r : Restores first ns rs ps) : ps.length = ns.length := by
    induction r with
    | nil => rfl
    | cons _ _ ih => exact congrArg Nat.succ ih
  exact ⟨valid, fun s hs => (FlatContract.screen_iff _).mp (all s hs).1,
    by simpa [sizes] using n frame.2.2.1, (frame_limit frame (ladder allowed).2.2.2 arity).2⟩

theorem binds {p q : Nat} {a b : List Statement} {u v : Bytes} {e f : Envelope}
    (pa : parse p a u = some e) (pb : parse q b v = some f)
    (h : seedBytes p a (u.take (u.length - e.body.length)) =
         seedBytes q b (v.take (v.length - f.body.length))) :
    p = q ∧ a = b ∧ e.records = f.records ∧ e.parts = f.parts := by
  have sa := (public_checks pa).1
  have sb := (public_checks pb).1
  obtain ⟨rfl, rfl, _⟩ := seed_injective sa sb h
  obtain ⟨mu, aok, ra⟩ := (parse_iff ..).mp pa
  obtain ⟨nu, bok, rb⟩ := (parse_iff ..).mp pb
  have eq := Option.some.inj (aok.symm.trans bok)
  subst nu
  exact Reader.bound_inputs sa sb ((Reader.read_iff ..).mpr ra) ((Reader.read_iff ..).mpr rb) h

end RecursiveV3.Schedule
