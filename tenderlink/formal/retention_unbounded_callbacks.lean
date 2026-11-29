import Std

/-!
Unbounded callback resource lemma, projecting retention_callbacks.qnt to identity
fields. Header is arbitrary, including repeated identical headers. Height,
generation and never-restored ghost acquisition clock are Nat. All exported tags
are retained in ghost history. Unlike the one-reference Quint lemma, an image
here may retain arbitrarily many acquisitions and aliases (a list of records).
Physical positions and role guards are deliberately forgotten; the pool lemma
handles those. This permissive abstraction is not a Rust refinement certificate.

Recovery is the complete latest-acknowledged snapshot. Export requires that
snapshot to equal the working image. Certificate admission, signature provenance,
backend atomicity, actual integer no-wrap, and application validity are not proved.
-/
namespace RetentionCallbacks

structure Acquisition (Header : Type) where
  generation : Nat
  birth : Nat
  header : Header
  deriving DecidableEq

structure Image (Header : Type) where
  height : Nat
  nextGen : Nat
  retained : List (Acquisition Header)
  deriving DecidableEq

structure Tag (Header : Type) where
  height : Nat
  acquisition : Acquisition Header
  deriving DecidableEq

structure State (Header : Type) where
  work : Image Header
  saved : Image Header
  clock : Nat
  exported : List (Tag Header)

variable {Header : Type}

def initial : State Header :=
  let i := Image.mk 0 1 []
  ⟨i, i, 0, []⟩

def Coherent (clock : Nat) (i : Image Header) : Prop :=
  ∀ a, a ∈ i.retained → a.generation < i.nextGen ∧
    0 < a.generation ∧ 0 < a.birth ∧ a.birth ≤ clock

-- A tag consumes a permanent watermark in BOTH complete images. If that
-- generation is retained at its height, it denotes the same acquisition.
-- This is proved by induction below, never used as an action guard.
def Watermark (t : Tag Header) (i : Image Header) : Prop :=
  t.height ≤ i.height ∧
  (i.height = t.height → t.acquisition.generation < i.nextGen ∧
    ∀ a, a ∈ i.retained → a.generation = t.acquisition.generation →
      a = t.acquisition)

def Safe (s : State Header) : Prop :=
  Coherent s.clock s.work ∧ Coherent s.clock s.saved ∧
  (∀ t, t ∈ s.exported →
    Watermark t s.work ∧ Watermark t s.saved ∧
    0 < t.acquisition.birth ∧ t.acquisition.birth ≤ s.clock)

def allocate (s : State Header) (header : Header) : State Header :=
  { s with
    work := { s.work with
      nextGen := s.work.nextGen + 1
      retained := ⟨s.work.nextGen, s.clock + 1, header⟩ :: s.work.retained }
    clock := s.clock + 1 }

-- Forget any records, or duplicate/alias existing records. Never fabricate an
-- acquisition. This abstracts role retirement/sharing without a fixed role bound.
def retain (s : State Header) (keep : List (Acquisition Header)) : State Header :=
  { s with work := { s.work with retained := keep } }

def reset (s : State Header) (height : Nat) : State Header :=
  { s with work := ⟨height, 1, []⟩ }

def checkpoint (s : State Header) : State Header := { s with saved := s.work }
def crash (s : State Header) : State Header := { s with work := s.saved }
def emit (s : State Header) (a : Acquisition Header) : State Header :=
  { s with exported := ⟨s.work.height, a⟩ :: s.exported }

-- No no-ABA/uniqueness predicate occurs in these operational premises.
-- Fresh allocation may roll back on crash before export. Reset may jump to ANY
-- strictly larger height and restarts the generation counter at 1.
inductive Step : State Header → State Header → Prop where
  | allocate (s) (header) : 0 < s.work.nextGen → Step s (allocate s header)
  | retain (s) (keep) : (∀ a, a ∈ keep → a ∈ s.work.retained) → Step s (retain s keep)
  | reset (s) (height) : s.work.height < height → Step s (reset s height)
  | checkpoint (s) : Step s (checkpoint s)
  | crash (s) : Step s (crash s)
  | emit (s) (a) : s.work = s.saved → a ∈ s.work.retained → Step s (emit s a)
  | stutter (s) : Step s s

-- Saved acquisitions remain coherent when a new allocation increments the
-- ghost clock, even though crash does not restore that clock.
theorem coherent_clock {i : Image Header} {c d : Nat}
    (h : Coherent c i) (hcd : c ≤ d) : Coherent d i := by
  intro a ha
  obtain ⟨hg, hp, hb, hc⟩ := h a ha
  exact ⟨hg, hp, hb, Nat.le_trans hc hcd⟩

theorem allocate_coherent (s : State Header) (header : Header)
    (hc : Coherent s.clock s.work) (hn : 0 < s.work.nextGen) :
    Coherent (allocate s header).clock (allocate s header).work := by
  intro a ha
  rcases List.mem_cons.mp ha with he | he
  · subst a
    simp [allocate, hn]
  · obtain ⟨hg, hp, hb, hclock⟩ := hc a he
    dsimp [allocate]
    exact ⟨by omega, hp, hb, by omega⟩

theorem allocate_watermark (s : State Header) (header : Header) (t : Tag Header)
    (h : Watermark t s.work) : Watermark t (allocate s header).work := by
  obtain ⟨hh, hw⟩ := h
  refine ⟨hh, ?_⟩
  intro he
  have hw := hw he
  constructor
  · dsimp [allocate]
    omega
  · intro a ha hg
    rcases List.mem_cons.mp ha with ha | ha
    · subst a
      dsimp at hg
      omega
    · exact hw.2 a ha hg

theorem retain_watermark (s : State Header) (keep : List (Acquisition Header))
    (hk : ∀ a, a ∈ keep → a ∈ s.work.retained) (t : Tag Header)
    (h : Watermark t s.work) : Watermark t (retain s keep).work := by
  refine ⟨h.1, ?_⟩
  intro he
  exact ⟨(h.2 he).1, fun a ha hg => (h.2 he).2 a (hk a ha) hg⟩

theorem reset_watermark (s : State Header) (height : Nat) (t : Tag Header)
    (h : Watermark t s.work) (hh : s.work.height < height) :
    Watermark t (reset s height).work := by
  constructor
  · dsimp [reset]
    exact Nat.le_trans h.1 (Nat.le_of_lt hh)
  · intro he
    dsimp [reset] at he
    have := h.1
    omega

-- Coherence alone does not say retained generations are unique. For a newly
-- exported tag we also need that fact, so derive it as a separate invariant.
def Unique (i : Image Header) : Prop :=
  ∀ a, a ∈ i.retained → ∀ b, b ∈ i.retained → a.generation = b.generation → a = b

def Inv (s : State Header) : Prop := Safe s ∧ Unique s.work ∧ Unique s.saved

theorem allocate_unique (s : State Header) (header : Header)
    (hc : Coherent s.clock s.work) (hu : Unique s.work) : Unique (allocate s header).work := by
  intro a ha b hb hg
  rcases List.mem_cons.mp ha with ha | ha <;> rcases List.mem_cons.mp hb with hb | hb
  · exact ha.trans hb.symm
  · subst a
    have := (hc b hb).1
    dsimp at hg
    omega
  · subst b
    have := (hc a ha).1
    dsimp at hg
    omega
  · exact hu a ha b hb hg

-- The new tag's watermark follows from invariants derived from allocation and
-- from the publication fence, not from an assumed uniqueness of exported tags.
theorem current_watermark (s : State Header) (a : Acquisition Header)
    (hc : Coherent s.clock s.work) (hu : Unique s.work) (ha : a ∈ s.work.retained) :
    Watermark ⟨s.work.height, a⟩ s.work := by
  refine ⟨Nat.le_refl _, ?_⟩
  intro _
  exact ⟨(hc a ha).1, fun b hb hg => hu b hb a ha hg⟩

theorem initial_inv : Inv (initial : State Header) := by
  simp [Inv, Safe, Coherent, Unique, initial]

theorem step_inv {s t : State Header} (h : Step s t) (hs : Inv s) : Inv t := by
  obtain ⟨⟨hw, hd, ht⟩, uw, ud⟩ := hs
  cases h with
  | allocate header hn =>
    refine ⟨⟨allocate_coherent _ _ hw hn, coherent_clock hd (Nat.le_succ _), ?_⟩,
      allocate_unique _ _ hw uw, ud⟩
    intro tag hm
    obtain ⟨ha, hb, hp, hc⟩ := ht tag hm
    exact ⟨allocate_watermark _ _ _ ha, hb, hp, Nat.le_trans hc (Nat.le_succ _)⟩
  | retain keep hk =>
    refine ⟨⟨(fun a ha => hw a (hk a ha)), hd, ?_⟩,
      (fun a ha b hb hg => uw a (hk a ha) b (hk b hb) hg), ud⟩
    intro tag hm
    obtain ⟨ha, hb, hp, hc⟩ := ht tag hm
    exact ⟨retain_watermark _ _ hk _ ha, hb, hp, hc⟩
  | reset height hh =>
    refine ⟨⟨by simp [Coherent, reset], hd, ?_⟩, by simp [Unique, reset], ud⟩
    intro tag hm
    obtain ⟨ha, hb, hp, hc⟩ := ht tag hm
    exact ⟨reset_watermark _ _ _ ha hh, hb, hp, hc⟩
  | checkpoint =>
    refine ⟨⟨hw, hw, ?_⟩, uw, uw⟩
    intro tag hm
    obtain ⟨ha, _, hp, hc⟩ := ht tag hm
    exact ⟨ha, ha, hp, hc⟩
  | crash =>
    refine ⟨⟨hd, hd, ?_⟩, ud, ud⟩
    intro tag hm
    obtain ⟨_, hb, hp, hc⟩ := ht tag hm
    exact ⟨hb, hb, hp, hc⟩
  | emit a fence ha =>
    refine ⟨⟨hw, hd, ?_⟩, uw, ud⟩
    intro tag hm
    change tag ∈ (Tag.mk s.work.height a :: s.exported) at hm
    rcases List.mem_cons.mp hm with he | he
    · subst tag
      have wm := current_watermark s a hw uw ha
      exact ⟨wm, by simpa only [emit, ← fence] using wm, (hw a ha).2.2⟩
    · exact ht tag he
  | stutter => exact ⟨⟨hw, hd, ht⟩, uw, ud⟩

inductive Reachable : State Header → Prop where
  | init : Reachable initial
  | step {s t} : Reachable s → Step s t → Reachable t

theorem reachable_inv {s : State Header} (h : Reachable s) : Inv s := by
  induction h with
  | init => exact initial_inv
  | step _ h ih => exact step_inv h ih

-- Identity projection of successful callback admission. Actual admission also
-- checks exact header and latch status; no validity consequence is inferred.
def Matches (s : State Header) (t : Tag Header) (a : Acquisition Header) : Prop :=
  a ∈ s.work.retained ∧ s.work.height = t.height ∧
  a.generation = t.acquisition.generation ∧ a.header = t.acquisition.header

theorem callback_same_acquisition {s : State Header} (hr : Reachable s)
    {t : Tag Header} (ht : t ∈ s.exported) {a : Acquisition Header}
    (hm : Matches s t a) : a = t.acquisition := by
  have hw := ((reachable_inv hr).1.2.2 t ht).1
  exact (hw.2 hm.2.1).2 a hm.1 hm.2.2.1

theorem callback_same_birth {s : State Header} (hr : Reachable s)
    {t : Tag Header} (ht : t ∈ s.exported) {a : Acquisition Header}
    (hm : Matches s t a) : a.birth = t.acquisition.birth := by
  exact congrArg Acquisition.birth (callback_same_acquisition hr ht hm)

-- Fresh birth is strictly later than ALL previous exports, even when an
-- unpublished generation is reused after crash. Birth is a proof-only clock.
theorem fresh_birth_after_all_exports {s : State Header} (hr : Reachable s)
    {t : Tag Header} (ht : t ∈ s.exported) : t.acquisition.birth < s.clock + 1 := by
  have hc := ((reachable_inv hr).1.2.2 t ht).2.2.2
  omega

theorem fresh_rejects_old_exports {s : State Header} (hr : Reachable s)
    (header : Header) (hn : 0 < s.work.nextGen)
    {t : Tag Header} (ht : t ∈ s.exported) :
    ¬ Matches (allocate s header) t ⟨s.work.nextGen, s.clock + 1, header⟩ := by
  intro hm
  have he := callback_same_birth (Reachable.step hr (Step.allocate s header hn)) ht hm
  have hl := fresh_birth_after_all_exports hr ht
  dsimp at he
  omega

theorem export_history_monotone {s u : State Header} (h : Step s u)
    {t : Tag Header} (ht : t ∈ s.exported) : t ∈ u.exported := by
  cases h <;> first | exact ht | exact List.mem_cons_of_mem _ ht

-- Reachable nonvacuity and discriminating witnesses, with the SAME header.
def oldTag (header : Header) : Tag Header := ⟨0, ⟨1, 1, header⟩⟩
def first (header : Header) := allocate (initial : State Header) header
def published (header : Header) := emit (checkpoint (first header)) ⟨1, 1, header⟩
def afterCrash (header : Header) := crash (retain (published header) [])
def reused (header : Header) := allocate (retain (published header) []) header
def higher (header : Header) := allocate (reset (published header) 1) header
def unpublishedReused (header : Header) := allocate (crash (first header)) header

theorem first_reachable (header : Header) : Reachable (first header) :=
  .step .init (.allocate _ _ (by exact Nat.zero_lt_succ _))

theorem published_reachable (header : Header) : Reachable (published header) :=
  .step (.step (first_reachable header) (.checkpoint _)) (.emit _ _ rfl (by simp [checkpoint, first, allocate, initial]))

theorem afterCrash_reachable (header : Header) : Reachable (afterCrash header) :=
  .step (.step (published_reachable header) (.retain _ [] (by simp))) (.crash _)

theorem reused_reachable (header : Header) : Reachable (reused header) :=
  .step (.step (published_reachable header) (.retain _ [] (by simp))) (.allocate _ _ (by exact Nat.zero_lt_succ _))

theorem higher_reachable (header : Header) : Reachable (higher header) :=
  .step (.step (published_reachable header) (.reset _ 1 (by exact Nat.zero_lt_succ _))) (.allocate _ _ (by exact Nat.zero_lt_succ _))

theorem unpublishedReused_reachable (header : Header) : Reachable (unpublishedReused header) :=
  .step (.step (first_reachable header) (.crash _)) (.allocate _ _ (by exact Nat.zero_lt_succ _))

theorem afterCrash_accepts (header : Header) :
    oldTag header ∈ (afterCrash header).exported ∧
    Matches (afterCrash header) (oldTag header) ⟨1, 1, header⟩ := by
  simp [Matches, oldTag, afterCrash, retain, published, emit, checkpoint, first, allocate, crash, initial]

theorem reused_rejects (header : Header) :
    (reused header).work.retained = [⟨2, 2, header⟩] ∧
    oldTag header ∈ (reused header).exported ∧
    ¬ Matches (reused header) (oldTag header) ⟨2, 2, header⟩ := by
  simp [Matches, oldTag, reused, retain, published, emit, checkpoint, first, allocate, initial]

theorem higher_rejects (header : Header) :
    (higher header).work.retained = [⟨1, 2, header⟩] ∧
    oldTag header ∈ (higher header).exported ∧
    ¬ Matches (higher header) (oldTag header) ⟨1, 2, header⟩ := by
  simp [Matches, oldTag, higher, reset, published, emit, checkpoint, first, allocate, initial]

theorem unpublished_rollback (header : Header) :
    (first header).work.retained = [⟨1, 1, header⟩] ∧
    (unpublishedReused header).work.retained = [⟨1, 2, header⟩] ∧
    (unpublishedReused header).exported = [] := by
  simp [unpublishedReused, first, allocate, crash, initial]

-- Keep an old acquisition while allocating another with the identical header.
-- Old callbacks remain admissible ONLY for that old acquisition.
def overlap (header : Header) := allocate (published header) header

theorem overlap_reachable (header : Header) : Reachable (overlap header) :=
  .step (published_reachable header) (.allocate _ _ (by exact Nat.zero_lt_succ _))

theorem overlap_accepts_old (header : Header) :
    (overlap header).work.retained = [⟨2, 2, header⟩, ⟨1, 1, header⟩] ∧
    oldTag header ∈ (overlap header).exported ∧
    Matches (overlap header) (oldTag header) ⟨1, 1, header⟩ := by
  simp [Matches, oldTag, overlap, published, emit, checkpoint, first, allocate, initial]

-- Toy negative control: intentionally call emit WITHOUT its Step fence guard.
-- The resulting pure trace has tag reuse, and is proved unreachable in Step.
def unfenced (header : Header) :=
  allocate (crash (emit (first header) ⟨1, 1, header⟩)) header

theorem missing_fence_control (header : Header) :
    oldTag header ∈ (unfenced header).exported ∧
    Matches (unfenced header) (oldTag header) ⟨1, 2, header⟩ ∧
    (2 : Nat) ≠ (oldTag header).acquisition.birth := by
  simp [Matches, oldTag, unfenced, first, allocate, crash, emit, initial]

theorem missing_fence_unreachable (header : Header) : ¬ Reachable (unfenced header) := by
  intro hr
  obtain ⟨ht, hm, hn⟩ := missing_fence_control header
  exact hn (callback_same_birth hr ht hm)

#print axioms reachable_inv
#print axioms fresh_rejects_old_exports
#print axioms export_history_monotone
#print axioms overlap_reachable
#print axioms overlap_accepts_old
#print axioms missing_fence_control
#print axioms missing_fence_unreachable
#print axioms callback_same_acquisition
#print axioms callback_same_birth
#print axioms fresh_birth_after_all_exports
#print axioms afterCrash_reachable
#print axioms afterCrash_accepts
#print axioms reused_reachable
#print axioms reused_rejects
#print axioms higher_reachable
#print axioms higher_rejects
#print axioms unpublishedReused_reachable
#print axioms unpublished_rollback
end RetentionCallbacks
