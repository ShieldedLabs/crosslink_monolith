import Std

/-! One honest signing identity, bounded CURRENT image, unbounded ghost history.
No storage bytes, Rust refinement, quorum/polka or transport theorem is claimed.
Checkpoint means acknowledged, atomic, complete-image, nonrollback replacement.
The operational guards below inspect only the two images, never ghost history. -/
namespace Tenderlink.Durability
noncomputable section
universe u
variable {V : Type u}

inductive Kind | generic | pc deriving DecidableEq, Repr
structure Front where
  h : Nat
  r : Nat
  deriving DecidableEq, Repr

def Before (a b : Front) : Prop := a.h < b.h ∨ (a.h = b.h ∧ a.r < b.r)
def LE (a b : Front) : Prop := a.h < b.h ∨ (a.h = b.h ∧ a.r ≤ b.r)

private theorem le_refl (a : Front) : LE a a := by unfold LE; omega
private theorem before_le {a b : Front} (h : Before a b) : LE a b := by
  unfold Before LE at *; omega
private theorem le_trans {a b c : Front} (h : LE a b) (g : LE b c) : LE a c := by
  unfold LE at *; omega
private theorem before_le_trans {a b c : Front} (h : Before a b) (g : LE b c) : Before a c := by
  unfold Before LE at *; omega
private theorem le_before_trans {a b c : Front} (h : LE a b) (g : Before b c) : Before a c := by
  unfold Before LE at *; omega
private theorem le_cases {a b : Front} (h : LE a b) : Before a b ∨ a = b := by
  by_cases hh : a.h = b.h
  · by_cases hr : a.r = b.r
    · right; cases a; cases b; simp_all
    · left; unfold Before LE at *; omega
  · left; unfold Before LE at *; omega
private theorem not_before_self (a : Front) : ¬ Before a a := by unfold Before; omega

structure Record (V : Type u) where
  pos : Front
  kind : Kind
  val : Option V

structure Lock (V : Type u) where
  round : Nat
  val : V

/-- Actual memory has two optional intents, two own-record bits, and one lock.
An own bit materializes the semantic record named by its current intent. -/
structure Image (V : Type u) where
  pos : Front
  intent : Kind → Option (Option V)
  own : Kind → Bool
  lock : Option (Lock V)

abbrev History (V : Type u) := Record V → Prop

def rec (i : Image V) (k : Kind) (v : Option V) : Record V := ⟨i.pos, k, v⟩
def Current (i : Image V) (a : Record V) : Prop :=
  a.pos = i.pos ∧ i.intent a.kind = some a.val
def Authorized (i : Image V) (a : Record V) : Prop := Before a.pos i.pos ∨ Current i a
def Own (i : Image V) (a : Record V) : Prop := Current i a ∧ i.own a.kind = true

def origin (i : Image V) (l : Lock V) : Record V := ⟨⟨i.pos.h, l.round⟩, .pc, some l.val⟩
def Covers (i : Image V) (a : Record V) : Prop :=
  ∀ v, a.kind = .pc → a.val = some v → a.pos.h = i.pos.h →
    ∃ l, i.lock = some l ∧ a.pos.r ≤ l.round ∧ (a.pos.r = l.round → v = l.val)

def fresh : Image V := ⟨⟨0,0⟩, fun _ => none, fun _ => false, none⟩
def putIntent (i : Image V) (k : Kind) (v : Option V) : Image V := by
  classical
  exact { i with
    intent := fun j => if j = k then some v else i.intent j
    own := fun j => if j = k then false else i.own j
    lock := match k, v with | .pc, some x => some ⟨i.pos.r,x⟩ | _, _ => i.lock }
def putOwn (i : Image V) (k : Kind) : Image V :=
  { i with own := fun j => if j = k then true else i.own j }
def roundNext (i : Image V) (r : Nat := i.pos.r+1) : Image V :=
  { i with pos := ⟨i.pos.h, r⟩, intent := fun _ => none, own := fun _ => false }
def heightNext (i : Image V) (h : Nat := i.pos.h+1) : Image V :=
  ⟨⟨h,0⟩, fun _ => none, fun _ => false, none⟩

/-- The relock condition from Quint: same value, or strictly later round. -/
def MayPrepare (i : Image V) (k : Kind) (v : Option V) : Prop :=
  ∀ x l, k = .pc → v = some x → i.lock = some l → x = l.val ∨ l.round < i.pos.r

structure State (V : Type u) where
  work : Image V
  durable : Image V
  authority : History V
  signed : History V
  published : History V

def initial : State V := ⟨fresh, fresh, fun _ => False, fun _ => False, fun _ => False⟩
def prepare (s : State V) (k : Kind) (v : Option V) : State V :=
  { s with work := putIntent s.work k v }
def checkpoint (s : State V) : State V :=
  { s with durable := s.work, authority := fun a => s.authority a ∨ Current s.work a }
def materialize (s : State V) (k : Kind) (v : Option V) : State V :=
  { s with work := putOwn s.work k, signed := fun a => s.signed a ∨ a = rec s.work k v }
def publish (s : State V) (a : Record V) : State V :=
  { s with published := fun b => s.published b ∨ b = a }
def retireRound (s : State V) (r : Nat := s.work.pos.r+1) : State V :=
  { s with work := roundNext s.work r }
def retireHeight (s : State V) (h : Nat := s.work.pos.h+1) : State V :=
  { s with work := heightNext s.work h }
def crash (s : State V) : State V := { s with work := s.durable }

/-- No history is consulted: pending choices must be identical on disk first. -/
def ReadyToRetire (s : State V) : Prop := ∀ a, Current s.work a → Current s.durable a

inductive Step : State V → State V → Prop
  | prepare (s) (k) (v) (empty : s.work.intent k = none)
      (allowed : MayPrepare s.work k v) : Step s (prepare s k v)
  | checkpoint (s) : Step s (checkpoint s)
  | sign (s) (k) (v) (intent : s.work.intent k = some v)
      (front : s.work.pos = s.durable.pos)
      (committed : s.durable.intent k = some v)
      (lock : s.work.lock = s.durable.lock) : Step s (materialize s k v)
  | publish (s) (a) (working : Own s.work a) (committed : Own s.durable a) : Step s (publish s a)
  | round (s) (ready : ReadyToRetire s) : Step s (retireRound s)
  | height (s) (ready : ReadyToRetire s) : Step s (retireHeight s)
  | roundJump (s) (r : Nat) (increasing : s.work.pos.r < r)
      (ready : ReadyToRetire s) : Step s (retireRound s r)
  | heightJump (s) (h : Nat) (increasing : s.work.pos.h < h)
      (ready : ReadyToRetire s) : Step s (retireHeight s h)
  | crash (s) : Step s (crash s)

inductive Reachable : State V → Prop
  | initial : Reachable initial
  | next {s t} : Reachable s → Step s t → Reachable t

/-- Induction assertions, not transition guards. -/
structure ImageInv (A S : History V) (i : Image V) : Prop where
  own : ∀ a, Own i a → S a
  intentLock : ∀ v, i.intent .pc = some (some v) → i.lock = some ⟨i.pos.r,v⟩
  lockPast : ∀ l, i.lock = some l → l.round ≤ i.pos.r
  lockOrigin : ∀ l, i.lock = some l → A (origin i l) ∨ Current i (origin i l)
  coverage : ∀ a, A a → Covers i a

structure Invariant (s : State V) : Prop where
  unique : ∀ a b, s.authority a → s.authority b → a.pos = b.pos → a.kind = b.kind → a.val = b.val
  authDurable : ∀ a, s.authority a → Authorized s.durable a
  authWork : ∀ a, s.authority a → Authorized s.work a
  currentDurable : ∀ a, Current s.durable a → s.authority a
  extendsDurable : s.durable.pos = s.work.pos → ∀ k v, s.durable.intent k = some v → s.work.intent k = some v
  order : LE s.durable.pos s.work.pos
  workInv : ImageInv s.authority s.signed s.work
  durableInv : ImageInv s.authority s.signed s.durable
  durableOrigin : ∀ l, s.durable.lock = some l → s.authority (origin s.durable l)
  signedAuth : ∀ a, s.signed a → s.authority a
  publishedSigned : ∀ a, s.published a → s.signed a

private theorem current_authorized {i : Image V} {a : Record V} (h : Current i a) : Authorized i a := Or.inr h
private theorem authorized_le {i : Image V} {a : Record V} (h : Authorized i a) : LE a.pos i.pos := by
  rcases h with h | h
  · exact before_le h
  · rw [h.1]; exact le_refl _
private theorem current_value {i : Image V} {a b : Record V}
    (ha : Current i a) (hb : Current i b) (hk : a.kind = b.kind) : a.val = b.val := by
  have h := ha.2
  rw [hk, hb.2] at h
  exact (Option.some.inj h).symm

private theorem image_mono {A B S T : History V} {i : Image V}
    (h : ImageInv A S i) (ha : ∀ a, A a → B a) (hs : ∀ a, S a → T a)
    (cover : ∀ a, B a → Covers i a) : ImageInv B T i := by
  exact ⟨fun a g => hs a (h.own a g), h.intentLock, h.lockPast,
    fun l g => (h.lockOrigin l g).imp (ha _) id, cover⟩

private theorem current_covered {A S : History V} {i : Image V}
    (hi : ImageInv A S i) {a : Record V} (ha : Current i a) : Covers i a := by
  intro v hk hv hh
  have hp : i.intent .pc = some (some v) := by simpa [hk, hv] using ha.2
  exact ⟨⟨i.pos.r,v⟩, hi.intentLock v hp, by simp [ha.1], fun _ => rfl⟩

private theorem authorized_extend {d w : Image V} {a : Record V}
    (ord : LE d.pos w.pos)
    (ext : d.pos = w.pos → ∀ k v, d.intent k = some v → w.intent k = some v)
    (ha : Authorized d a) : Authorized w a := by
  rcases ha with old | cur
  · exact Or.inl (before_le_trans old ord)
  · rcases le_cases ord with lt | eq
    · exact Or.inl (by rw [cur.1]; exact lt)
    · exact Or.inr ⟨cur.1.trans eq, ext eq _ _ cur.2⟩

private theorem initial_image : ImageInv (fun _ : Record V => False) (fun _ => False) fresh := by
  constructor
  · intro a h; simpa [Own, fresh] using h.2
  · intro v h; simp [fresh] at h
  · intro l h; simp [fresh] at h
  · intro l h; simp [fresh] at h
  · intro a h; exact False.elim h

theorem initial_invariant : Invariant (initial : State V) := by
  constructor
  · intro a b h; exact False.elim h
  · intro a h; exact False.elim h
  · intro a h; exact False.elim h
  · intro a h; simp [Current, initial, fresh] at h
  · intro _ k v h; simpa [initial] using h
  · exact le_refl _
  · exact initial_image
  · exact initial_image
  · intro l h; simp [initial, fresh] at h
  · intro a h; exact False.elim h
  · intro a h; exact False.elim h

private theorem prepare_preserves_current {i : Image V} {k : Kind} {v : Option V}
    (empty : i.intent k = none) {a : Record V} (h : Current i a) : Current (putIntent i k v) a := by
  classical
  have ne : a.kind ≠ k := by intro eq; simpa [eq, empty] using h.2
  exact ⟨h.1, by simpa [putIntent, ne] using h.2⟩

private theorem prepare_preserves_auth {i : Image V} {k : Kind} {v : Option V}
    (empty : i.intent k = none) {a : Record V} (h : Authorized i a) : Authorized (putIntent i k v) a := by
  rcases h with h | h
  · exact Or.inl h
  · exact Or.inr (prepare_preserves_current empty h)

private theorem prepare_image {A S : History V} {i : Image V} (hi : ImageInv A S i)
    {k : Kind} {v : Option V} (empty : i.intent k = none) (allowed : MayPrepare i k v) :
    ImageInv A S (putIntent i k v) := by
  classical
  constructor
  · intro a ha
    have ne : a.kind ≠ k := by
      intro eq
      simpa [Own, putIntent, eq] using ha.2
    apply hi.own a
    simpa [Own, Current, putIntent, ne] using ha
  · intro x hx
    cases k <;> cases v <;> simp [putIntent] at hx ⊢
    · exact hi.intentLock x hx
    · exact hi.intentLock x hx
    · subst x; rfl
  · intro l hl
    cases k <;> cases v <;> simp [putIntent] at hl ⊢
    · exact hi.lockPast l hl
    · exact hi.lockPast l hl
    · exact hi.lockPast l hl
    · subst l; exact Nat.le_refl _
  · intro l hl
    have unchanged (eq : (putIntent i k v).lock = i.lock) :
        A (origin (putIntent i k v) l) ∨ Current (putIntent i k v) (origin (putIntent i k v) l) := by
      have old : i.lock = some l := eq.symm.trans hl
      exact (hi.lockOrigin l old).imp id (prepare_preserves_current empty)
    cases k with
    | generic => exact unchanged (by cases v <;> rfl)
    | pc =>
      cases v with
      | none => exact unchanged rfl
      | some y =>
        have eq : (⟨i.pos.r,y⟩ : Lock V) = l := Option.some.inj hl
        subst l
        right
        simp [Current, origin, putIntent]
  · intro a ha x hk hv hh
    have old := hi.coverage a ha x hk hv hh
    cases k with
    | generic => cases v <;> simpa [putIntent] using old
    | pc =>
      cases v with
      | none => simpa [putIntent] using old
      | some y =>
        obtain ⟨l, hl, past, same⟩ := old
        have lp := hi.lockPast l hl
        have al := allowed y l rfl rfl hl
        refine ⟨⟨i.pos.r,y⟩, rfl, Nat.le_trans past lp, ?_⟩
        intro eq
        change a.pos.r = i.pos.r at eq
        have eql : a.pos.r = l.round := by omega
        have xy := same eql
        have yl : y = l.val := by rcases al with h | h; exact h; omega
        exact xy.trans yl.symm

private theorem prepare_invariant {s : State V} (hi : Invariant s) (k : Kind) (v : Option V)
    (empty : s.work.intent k = none) (allowed : MayPrepare s.work k v) : Invariant (prepare s k v) := by
  constructor
  · exact hi.unique
  · exact hi.authDurable
  · intro a ha; exact prepare_preserves_auth empty (hi.authWork a ha)
  · exact hi.currentDurable
  · intro eq j x hx
    have cur : Current s.work (rec s.durable j x) := ⟨eq, hi.extendsDurable eq j x hx⟩
    exact (prepare_preserves_current empty cur).2
  · exact hi.order
  · exact prepare_image hi.workInv empty allowed
  · exact hi.durableInv
  · exact hi.durableOrigin
  · exact hi.signedAuth
  · exact hi.publishedSigned

private theorem authorized_current_value {i : Image V} {a b : Record V}
    (ha : Authorized i a) (hb : Current i b) (hp : a.pos = b.pos) (hk : a.kind = b.kind) : a.val = b.val := by
  rcases ha with old | cur
  · have bad : Before i.pos i.pos := by simpa [hp, hb.1] using old
    exact False.elim (not_before_self _ bad)
  · exact current_value cur hb hk

private theorem checkpoint_invariant {s : State V} (hi : Invariant s) : Invariant (checkpoint s) := by
  have cover : ∀ a, (s.authority a ∨ Current s.work a) → Covers s.work a := by
    intro a ha
    exact ha.elim (hi.workInv.coverage a) (current_covered hi.workInv)
  have wi : ImageInv (fun a => s.authority a ∨ Current s.work a) s.signed s.work :=
    image_mono hi.workInv (fun _ => Or.inl) (fun _ h => h) cover
  constructor
  · intro a b ha hb hp hk
    rcases ha with ha | ha <;> rcases hb with hb | hb
    · exact hi.unique a b ha hb hp hk
    · exact authorized_current_value (hi.authWork a ha) hb hp hk
    · exact (authorized_current_value (hi.authWork b hb) ha hp.symm hk.symm).symm
    · exact current_value ha hb hk
  · intro a ha; exact ha.elim (hi.authWork a) Or.inr
  · intro a ha; exact ha.elim (hi.authWork a) Or.inr
  · intro a ha; exact Or.inr ha
  · intro _ k v h; exact h
  · exact le_refl _
  · exact wi
  · exact wi
  · intro l hl; exact hi.workInv.lockOrigin l hl
  · intro a ha; exact Or.inl (hi.signedAuth a ha)
  · exact hi.publishedSigned

private theorem current_eq_rec {i : Image V} {a : Record V} {k : Kind} {v : Option V}
    (ha : Current i a) (hk : a.kind = k) (hv : i.intent k = some v) : a = rec i k v := by
  have eq : a.val = v := Option.some.inj (by simpa [hk, hv] using ha.2.symm)
  cases a
  simp_all [rec, Current]

private theorem sign_image {A S : History V} {i : Image V} (hi : ImageInv A S i)
    (k : Kind) (v : Option V) (hv : i.intent k = some v) :
    ImageInv A (fun a => S a ∨ a = rec i k v) (putOwn i k) := by
  constructor
  · intro a ha
    by_cases hk : a.kind = k
    · right; exact current_eq_rec ha.1 hk hv
    · left; apply hi.own a; simpa [Own, Current, putOwn, hk] using ha
  · exact hi.intentLock
  · exact hi.lockPast
  · exact hi.lockOrigin
  · exact hi.coverage

private theorem sign_invariant {s : State V} (hi : Invariant s) (k : Kind) (v : Option V)
    (intent : s.work.intent k = some v) (front : s.work.pos = s.durable.pos)
    (committed : s.durable.intent k = some v) : Invariant (materialize s k v) := by
  have newAuth : s.authority (rec s.work k v) := hi.currentDurable _ ⟨front, committed⟩
  constructor
  · exact hi.unique
  · exact hi.authDurable
  · exact hi.authWork
  · exact hi.currentDurable
  · exact hi.extendsDurable
  · exact hi.order
  · exact sign_image hi.workInv k v intent
  · exact image_mono hi.durableInv (fun _ h => h) (fun _ => Or.inl) hi.durableInv.coverage
  · exact hi.durableOrigin
  · intro a ha
    rcases ha with ha | rfl
    · exact hi.signedAuth a ha
    · exact newAuth
  · intro a ha; exact Or.inl (hi.publishedSigned a ha)

private theorem publish_invariant {s : State V} (hi : Invariant s) (a : Record V)
    (committed : Own s.durable a) : Invariant (publish s a) := by
  constructor
  · exact hi.unique
  · exact hi.authDurable
  · exact hi.authWork
  · exact hi.currentDurable
  · exact hi.extendsDurable
  · exact hi.order
  · exact hi.workInv
  · exact hi.durableInv
  · exact hi.durableOrigin
  · exact hi.signedAuth
  · intro b hb
    rcases hb with hb | rfl
    · exact hi.publishedSigned b hb
    · exact hi.durableInv.own b committed

private theorem round_before (i : Image V) (r : Nat) (inc : i.pos.r < r) :
    Before i.pos (roundNext i r).pos := by
  unfold Before roundNext; simp [inc]
private theorem height_before (i : Image V) (h : Nat) (inc : i.pos.h < h) :
    Before i.pos (heightNext i h).pos := by
  unfold Before heightNext; simp [inc]

private theorem round_image {s : State V} (hi : Invariant s) (r : Nat)
    (inc : s.work.pos.r < r) (ready : ReadyToRetire s) :
    ImageInv s.authority s.signed (roundNext s.work r) := by
  constructor
  · intro a ha; simp [Own, roundNext] at ha
  · intro v hv; simp [roundNext] at hv
  · intro l hl
    have hp := hi.workInv.lockPast l hl
    change l.round ≤ r
    omega
  · intro l hl
    left
    rcases hi.workInv.lockOrigin l hl with ha | hc
    · exact ha
    · exact hi.currentDurable _ (ready _ hc)
  · intro a ha; exact hi.workInv.coverage a ha

private theorem height_image {s : State V} (hi : Invariant s) (h : Nat) (inc : s.work.pos.h < h) :
    ImageInv s.authority s.signed (heightNext s.work h) := by
  constructor
  · intro a ha; simp [Own, heightNext] at ha
  · intro v hv; simp [heightNext] at hv
  · intro l hl; simp [heightNext] at hl
  · intro l hl; simp [heightNext] at hl
  · intro a ha v hk hv hh
    have past := authorized_le (hi.authWork a ha)
    change a.pos.h = h at hh
    unfold LE at past
    omega

private theorem round_invariant {s : State V} (hi : Invariant s) (r : Nat)
    (inc : s.work.pos.r < r) (ready : ReadyToRetire s) : Invariant (retireRound s r) := by
  have later := round_before s.work r inc
  constructor
  · exact hi.unique
  · exact hi.authDurable
  · intro a ha; exact Or.inl (le_before_trans (authorized_le (hi.authWork a ha)) later)
  · exact hi.currentDurable
  · intro eq
    have bad := le_before_trans hi.order later
    change s.durable.pos = (roundNext s.work r).pos at eq
    rw [eq] at bad
    exact False.elim (not_before_self _ bad)
  · exact le_trans hi.order (before_le later)
  · exact round_image hi r inc ready
  · exact hi.durableInv
  · exact hi.durableOrigin
  · exact hi.signedAuth
  · exact hi.publishedSigned

private theorem height_invariant {s : State V} (hi : Invariant s) (h : Nat)
    (inc : s.work.pos.h < h) : Invariant (retireHeight s h) := by
  have later := height_before s.work h inc
  constructor
  · exact hi.unique
  · exact hi.authDurable
  · intro a ha; exact Or.inl (le_before_trans (authorized_le (hi.authWork a ha)) later)
  · exact hi.currentDurable
  · intro eq
    have bad := le_before_trans hi.order later
    change s.durable.pos = (heightNext s.work h).pos at eq
    rw [eq] at bad
    exact False.elim (not_before_self _ bad)
  · exact le_trans hi.order (before_le later)
  · exact height_image hi h inc
  · exact hi.durableInv
  · exact hi.durableOrigin
  · exact hi.signedAuth
  · exact hi.publishedSigned

private theorem crash_invariant {s : State V} (hi : Invariant s) : Invariant (crash s) := by
  constructor
  · exact hi.unique
  · exact hi.authDurable
  · exact hi.authDurable
  · exact hi.currentDurable
  · intro _ k v h; exact h
  · exact le_refl _
  · exact hi.durableInv
  · exact hi.durableInv
  · exact hi.durableOrigin
  · exact hi.signedAuth
  · exact hi.publishedSigned

/-- The complete operational relation preserves the asserted invariant. -/
theorem invariant_step {s t : State V} (hi : Invariant s) (step : Step s t) : Invariant t := by
  cases step with
  | prepare k v empty allowed => exact prepare_invariant hi k v empty allowed
  | checkpoint => exact checkpoint_invariant hi
  | sign k v intent front committed _ => exact sign_invariant hi k v intent front committed
  | publish a _ committed => exact publish_invariant hi a committed
  | round ready => exact round_invariant hi _ (Nat.lt_succ_self _) ready
  | height => exact height_invariant hi _ (Nat.lt_succ_self _)
  | roundJump r inc ready => exact round_invariant hi r inc ready
  | heightJump h inc _ => exact height_invariant hi h inc
  | crash => exact crash_invariant hi

/-- Arbitrarily long executions, arbitrary natural heights/rounds and value type. -/
theorem reachable_invariant {s : State V} (h : Reachable s) : Invariant s := by
  induction h with
  | initial => exact initial_invariant
  | next _ step ih => exact invariant_step ih step

/-- Semantic signatures, including nil, cannot disagree at the same key. -/
def NoEquivocation (H : History V) : Prop :=
  ∀ a b, H a → H b → a.pos = b.pos → a.kind = b.kind → a.val = b.val

structure Safety (s : State V) : Prop where
  authority_no_equivocation : NoEquivocation s.authority
  signature_no_equivocation : NoEquivocation s.signed
  publication_no_equivocation : NoEquivocation s.published
  signatures_authorized : ∀ a, s.signed a → s.authority a
  publications_signed : ∀ a, s.published a → s.signed a
  authority_durable : ∀ a, s.authority a → Authorized s.durable a
  authority_working : ∀ a, s.authority a → Authorized s.work a
  durable_lock_origin : ∀ l, s.durable.lock = some l → s.authority (origin s.durable l)
  working_lock_origin : ∀ l, s.work.lock = some l →
    s.authority (origin s.work l) ∨ Current s.work (origin s.work l)
  durable_lock_coverage : ∀ a, s.authority a → Covers s.durable a
  working_lock_coverage : ∀ a, s.authority a → Covers s.work a
  signatures_lock_preserved : ∀ a, s.signed a → Covers s.durable a
  no_revival : ∀ a, s.signed a → LE a.pos s.work.pos ∧ LE a.pos s.durable.pos
  durable_not_ahead : LE s.durable.pos s.work.pos

theorem reachable_safety {s : State V} (h : Reachable s) : Safety s := by
  have hi := reachable_invariant h
  constructor
  · exact hi.unique
  · intro a b ha hb; exact hi.unique a b (hi.signedAuth a ha) (hi.signedAuth b hb)
  · intro a b ha hb
    exact hi.unique a b (hi.signedAuth a (hi.publishedSigned a ha))
      (hi.signedAuth b (hi.publishedSigned b hb))
  · exact hi.signedAuth
  · exact hi.publishedSigned
  · exact hi.authDurable
  · exact hi.authWork
  · exact hi.durableOrigin
  · exact hi.workInv.lockOrigin
  · exact hi.durableInv.coverage
  · exact hi.workInv.coverage
  · intro a ha; exact hi.durableInv.coverage a (hi.signedAuth a ha)
  · intro a ha
    exact ⟨authorized_le (hi.authWork a (hi.signedAuth a ha)),
      authorized_le (hi.authDurable a (hi.signedAuth a ha))⟩
  · exact hi.order

/-- Infinite executions are covered at every finite observation index. -/
theorem execution_safety (run : Nat → State V) (start : run 0 = initial)
    (steps : ∀ n, Step (run n) (run (n+1))) : ∀ n, Safety (run n) := by
  have reach : ∀ n, Reachable (run n) := by
    intro n
    induction n with
    | zero => rw [start]; exact .initial
    | succ n ih => exact .next ih (steps n)
  exact fun n => reachable_safety (reach n)

/-- An arbitrary finite continuation. No bound is placed on its length. -/
inductive Path : State V → State V → Prop
  | refl (s) : Path s s
  | next {s t w} : Path s t → Step t w → Path s w

theorem Path.reachable {s t : State V} (p : Path s t) (h : Reachable s) : Reachable t := by
  induction p with
  | refl => exact h
  | next _ step ih => exact .next ih step

/-- No operational transition revokes historical authority or signed evidence. -/
theorem step_history_monotone {s t : State V} (h : Step s t) :
    (∀ a, s.authority a → t.authority a) ∧
    (∀ a, s.signed a → t.signed a) ∧ (∀ a, s.published a → t.published a) := by
  cases h <;> simp only [prepare, checkpoint, materialize, publish, retireRound, retireHeight, crash]
  all_goals constructor
  all_goals first | exact (fun _ h => Or.inl h) | exact (fun _ h => h) | skip
  all_goals constructor
  all_goals first | exact (fun _ h => Or.inl h) | exact (fun _ h => h)

theorem step_durable_monotone {s t : State V} (hs : Reachable s) (h : Step s t) :
    LE s.durable.pos t.durable.pos := by
  cases h with
  | checkpoint => exact (reachable_invariant hs).order
  | prepare => exact le_refl _
  | sign => exact le_refl _
  | publish => exact le_refl _
  | round => exact le_refl _
  | height => exact le_refl _
  | roundJump => exact le_refl _
  | heightJump => exact le_refl _
  | crash => exact le_refl _

theorem Path.durable_monotone {s t : State V} (p : Path s t) (hs : Reachable s) :
    LE s.durable.pos t.durable.pos := by
  induction p with
  | refl => exact le_refl _
  | next path step ih => exact le_trans ih (step_durable_monotone (path.reachable hs) step)

/-- Once DURABLY retired, a frontier is never current again, even after crashes.
A merely volatile retirement may be forgotten, as intended. -/
theorem retired_never_current {s t : State V} {f : Front} (hs : Reachable s)
    (p : Path s t) (retired : Before f s.durable.pos) : Before f t.work.pos := by
  exact before_le_trans (before_le_trans retired (p.durable_monotone hs))
    (reachable_invariant (p.reachable hs)).order

/-- Checkpoint cannot newly authorize a retired key; no ghost-history guard. -/
theorem checkpoint_no_recreation {s : State V} {a : Record V} (hs : Reachable s)
    (retired : Before a.pos s.durable.pos) :
    (checkpoint s).authority a ↔ s.authority a := by
  constructor
  · intro h
    rcases h with h | h
    · exact h
    · have bad := before_le_trans retired (reachable_invariant hs).order
      rw [h.1] at bad
      exact False.elim (not_before_self _ bad)
  · exact Or.inl

/- Explicit nonvacuity proofs. These are kernel-checked symbolic witnesses,
not evaluation of a finite state search. -/
namespace Witness

def prepared (x : V) : State V := prepare initial .pc (some x)
def committed (x : V) : State V := checkpoint (prepared x)
def retired (x : V) : State V := checkpoint (retireRound (committed x))
def relocked (x y : V) : State V := checkpoint (prepare (retired x) .pc (some y))
def nilCommitted (x : V) : State V := checkpoint (prepare (retired x) .pc none)
def higher (x : V) : State V := checkpoint (retireHeight (retired x))
def signedOnce (x : V) : State V := materialize (committed x) .pc (some x)
def resigned (x : V) : State V := materialize (crash (signedOnce x)) .pc (some x)
def emitted (x : V) : State V :=
  publish (checkpoint (signedOnce x)) (rec (committed x).work .pc (some x))

theorem checkpoint_ready (s : State V) : ReadyToRetire (checkpoint s) := fun _ h => h

theorem prepared_reachable (x : V) : Reachable (prepared x) := by
  apply Reachable.next Reachable.initial
  apply Step.prepare
  · rfl
  · intro y l _ _ hl
    simp [initial, fresh] at hl

theorem committed_reachable (x : V) : Reachable (committed x) :=
  .next (prepared_reachable x) (.checkpoint _)

theorem retired_reachable (x : V) : Reachable (retired x) :=
  .next (.next (committed_reachable x) (.round _ (checkpoint_ready _))) (.checkpoint _)

theorem relocked_reachable (x y : V) : Reachable (relocked x y) := by
  apply Reachable.next _ (.checkpoint _)
  apply Reachable.next (retired_reachable x)
  apply Step.prepare
  · rfl
  · intro z l _ _ hl
    have eq : (⟨0,x⟩ : Lock V) = l := Option.some.inj hl
    subst l
    right
    exact Nat.zero_lt_succ 0

theorem nil_reachable (x : V) : Reachable (nilCommitted x) := by
  apply Reachable.next _ (.checkpoint _)
  apply Reachable.next (retired_reachable x)
  apply Step.prepare
  · rfl
  · intro y l _ hv; cases hv

theorem higher_reachable (x : V) : Reachable (higher x) :=
  .next (.next (retired_reachable x) (.height _ (checkpoint_ready _))) (.checkpoint _)

theorem signed_reachable (x : V) : Reachable (signedOnce x) := by
  apply Reachable.next (committed_reachable x)
  apply Step.sign <;> rfl

theorem resigned_reachable (x : V) : Reachable (resigned x) := by
  apply Reachable.next (.next (signed_reachable x) (.crash _))
  apply Step.sign <;> rfl

theorem emitted_reachable (x : V) : Reachable (emitted x) := by
  apply Reachable.next (.next (signed_reachable x) (.checkpoint _))
  apply Step.publish
  all_goals constructor
  all_goals first | rfl | exact ⟨rfl, rfl⟩

/-- A prepared lock can disappear at a crash, with no semantic authorization. -/
theorem prepared_crash (x : V) :
    Reachable (crash (prepared x)) ∧ (crash (prepared x)).work = fresh ∧
    (∀ a, ¬ (crash (prepared x)).authority a) := by
  exact ⟨.next (prepared_reachable x) (.crash _), rfl, fun _ h => h⟩

/-- Irreversible lock/authorization exists BEFORE any signature bytes. -/
theorem lock_before_signature (x : V) :
    Reachable (committed x) ∧ (committed x).durable.lock = some ⟨0,x⟩ ∧
    (committed x).authority ⟨⟨0,0⟩,.pc,some x⟩ ∧ (∀ a, ¬ (committed x).signed a) := by
  refine ⟨committed_reachable x, rfl, Or.inr ?_, fun _ h => h⟩
  exact ⟨rfl, rfl⟩

/-- Recovery can re-sign the identical semantic choice without adding another. -/
theorem resign_same (x : V) :
    Reachable (resigned x) ∧
    (∀ a, (resigned x).signed a ↔ a = (⟨⟨0,0⟩,.pc,some x⟩ : Record V)) := by
  refine ⟨resigned_reachable x, ?_⟩
  intro a
  simp [resigned, signedOnce, materialize, committed, checkpoint, prepared,
    prepare, putIntent, rec, crash, initial, fresh]

/-- Nil keeps the old lock, and competing nonnil values can relock later. -/
theorem nil_and_relock (x y : V) :
    Reachable (nilCommitted x) ∧ Reachable (relocked x y) ∧
    (nilCommitted x).durable.lock = some ⟨0,x⟩ ∧
    (relocked x y).durable.lock = some ⟨1,y⟩ ∧
    (relocked x y).authority ⟨⟨0,0⟩,.pc,some x⟩ ∧
    (relocked x y).authority ⟨⟨0,1⟩,.pc,some y⟩ := by
  refine ⟨nil_reachable x, relocked_reachable x y, rfl, rfl, ?_, ?_⟩
  · exact Or.inl (Or.inl (Or.inr ⟨rfl,rfl⟩))
  · exact Or.inr ⟨rfl,rfl⟩

/-- Bounded current slots are cleared; only ghosts retain retired authority.
The round keeps the lock, while the higher height resets it. No signing needed. -/
theorem retirement_forgets (x : V) :
    Reachable (crash (retired x)) ∧ Reachable (crash (higher x)) ∧
    (∀ k, (crash (retired x)).work.intent k = none) ∧
    (crash (retired x)).work.lock = some ⟨0,x⟩ ∧
    (crash (higher x)).work.lock = none ∧
    (crash (higher x)).authority ⟨⟨0,0⟩,.pc,some x⟩ ∧
    (∀ a, ¬ (crash (higher x)).signed a) := by
  exact ⟨.next (retired_reachable x) (.crash _), .next (higher_reachable x) (.crash _),
    fun _ => rfl, rfl, rfl, Or.inl (Or.inl (Or.inr ⟨rfl,rfl⟩)), fun _ h => h⟩

/-- Publication witness includes the second checkpoint after materialization. -/
theorem publication (x : V) : Reachable (emitted x) ∧
    (emitted x).published ⟨⟨0,0⟩,.pc,some x⟩ :=
  ⟨emitted_reachable x, Or.inr rfl⟩

/-- Unbounded direct-jump nonvacuity: no hidden finite domain of frontiers. -/
def atHeight (h : Nat) : State V :=
  if h = 0 then initial else checkpoint (retireHeight initial h)
def atFrontier (h r : Nat) : State V :=
  if r = 0 then atHeight h else checkpoint (retireRound (atHeight h) r)

private theorem atHeight_shape (h : Nat) :
    (atHeight h : State V).work.pos = ⟨h,0⟩ ∧
    (atHeight h : State V).work = (atHeight h : State V).durable ∧
    (∀ k, (atHeight h : State V).work.intent k = none) ∧
    (atHeight h : State V).work.lock = none := by
  by_cases eq : h = 0
  · subst h; simp [atHeight, initial, fresh]
  · simp [atHeight, eq, checkpoint, retireHeight, heightNext]

private theorem atHeight_reachable (h : Nat) : Reachable (atHeight h : State V) := by
  by_cases eq : h = 0
  · simpa [atHeight, eq] using (Reachable.initial : Reachable (initial : State V))
  · simp only [atHeight, if_neg eq]
    apply Reachable.next _ (.checkpoint _)
    apply Reachable.next Reachable.initial
    apply Step.heightJump
    · change 0 < h; omega
    · intro a ha; exact ha

theorem arbitrary_frontier (h r : Nat) :
    Reachable (atFrontier h r : State V) ∧
    (atFrontier h r : State V).work.pos = ⟨h,r⟩ ∧
    (atFrontier h r : State V).work = (atFrontier h r : State V).durable ∧
    (∀ k, (atFrontier h r : State V).work.intent k = none) ∧
    (atFrontier h r : State V).work.lock = none := by
  have sh := atHeight_shape (V := V) h
  by_cases eq : r = 0
  · subst r
    simpa [atFrontier] using (show Reachable (atHeight h : State V) ∧ _ from ⟨atHeight_reachable h, sh⟩)
  · refine ⟨?_, ?_⟩
    · simp only [atFrontier, if_neg eq]
      apply Reachable.next _ (.checkpoint _)
      apply Reachable.next (atHeight_reachable h)
      apply Step.roundJump
      · rw [sh.1]; change 0 < r; omega
      · intro a ha; simpa [sh.2.1] using ha
    · simp [atFrontier, eq, checkpoint, retireRound, roundNext, sh.1, sh.2.2.2]

/-- At every natural frontier, an actual nonnil signature is reachable. -/
theorem arbitrary_signature (h r : Nat) (x : V) : ∃ s : State V,
    Reachable s ∧ s.signed ⟨⟨h,r⟩,.pc,some x⟩ ∧ s.durable.pos = ⟨h,r⟩ := by
  have hf := arbitrary_frontier (V := V) h r
  let p := prepare (atFrontier h r : State V) .pc (some x)
  have hp : Reachable p := by
    apply Reachable.next hf.1
    apply Step.prepare
    · exact hf.2.2.2.1 _
    · intro y l _ _ hl; rw [hf.2.2.2.2] at hl; cases hl
  refine ⟨materialize (checkpoint p) .pc (some x), ?_, ?_, hf.2.1⟩
  · apply Reachable.next (.next hp (.checkpoint _))
    apply Step.sign <;> rfl
  · right
    have pos : (checkpoint p).work.pos = ⟨h,r⟩ := hf.2.1
    simp only [rec, pos]

/-- The fence really excludes the pending PC/lock retirement sequence. -/
theorem pending_not_ready (x : V) : ¬ ReadyToRetire (prepared x) := by
  intro ready
  have bad := ready ⟨⟨0,0⟩,.pc,some x⟩ ⟨rfl,rfl⟩
  have impossible : (none : Option (Option V)) = some (some x) := bad.2
  cases impossible

/-- Deliberately bypassing the fence loses origin. This sequence is NOT a Step
execution, nor evidence of a Rust defect. It is a toy negative control. -/
theorem unfenced_loses_origin (x : V) :
    let bad := checkpoint (retireRound (prepared x))
    bad.durable.lock = some ⟨0,x⟩ ∧ ¬ bad.authority (origin bad.durable ⟨0,x⟩) ∧
    (∀ a, ¬ bad.signed a) := by
  refine ⟨rfl, ?_, fun _ h => h⟩
  intro ha
  rcases ha with ha | ha
  · exact ha
  · have impossible : (none : Option (Option V)) = some (some x) := ha.2
    cases impossible

end Witness

#print axioms initial_invariant
#print axioms invariant_step
#print axioms reachable_invariant
#print axioms reachable_safety
#print axioms execution_safety
#print axioms Witness.pending_not_ready
#print axioms Witness.unfenced_loses_origin
#print axioms step_history_monotone
#print axioms Path.durable_monotone
#print axioms retired_never_current
#print axioms checkpoint_no_recreation
#print axioms Witness.prepared_crash
#print axioms Witness.lock_before_signature
#print axioms Witness.resign_same
#print axioms Witness.nil_and_relock
#print axioms Witness.retirement_forgets
#print axioms Witness.publication
#print axioms Witness.arbitrary_frontier
#print axioms Witness.arbitrary_signature

end
end Tenderlink.Durability
