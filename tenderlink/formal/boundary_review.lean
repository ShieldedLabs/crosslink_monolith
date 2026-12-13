import retention_unbounded_pool
import retention_unbounded_callbacks

/-!
Independent reviewer corollaries and scope checks. These import only freshly
rebuilt author modules, not author-supplied oleans. No Rust refinement claim.
- All previously exported tags survive arbitrary finite future paths.
- Their watermark in BOTH images and birth-identity consequence persist.
- A crash may undo an unpublished higher-height reset, yet accept the ORIGINAL
  published acquisition, including when the header repeats.
- The no-intent premise of the four-position spare lemma is necessary.
-/
namespace BoundaryReview

namespace Callback
open RetentionCallbacks
variable {Header : Type}

inductive Future : State Header → State Header → Prop where
  | refl (s) : Future s s
  | step {s t u} : Future s t → Step t u → Future s u

theorem future_reachable {s u : State Header} (hr : Reachable s) (hf : Future s u) :
    Reachable u := by
  induction hf with
  | refl => exact hr
  | step _ h ih => exact Reachable.step ih h

theorem future_exported {s u : State Header} (hf : Future s u)
    {tag : Tag Header} (ht : tag ∈ s.exported) : tag ∈ u.exported := by
  induction hf with
  | refl => exact ht
  | step _ h ih => exact export_history_monotone h ih

theorem all_future_exported_watermarks {s u : State Header} (hr : Reachable s)
    (hf : Future s u) {tag : Tag Header} (ht : tag ∈ s.exported) :
    Watermark tag u.work ∧ Watermark tag u.saved := by
  have inv := reachable_inv (future_reachable hr hf)
  have hm := inv.1.2.2 tag (future_exported hf ht)
  exact ⟨hm.1, hm.2.1⟩

theorem all_future_matches_same_birth {s u : State Header} (hr : Reachable s)
    (hf : Future s u) {tag : Tag Header} (ht : tag ∈ s.exported)
    {a : Acquisition Header} (hm : Matches u tag a) :
    a = tag.acquisition ∧ a.birth = tag.acquisition.birth := by
  have same := callback_same_acquisition (future_reachable hr hf) (future_exported hf ht) hm
  exact ⟨same, congrArg Acquisition.birth same⟩

-- A higher work height is not itself monotone: only published watermarks are.
def heightRollback (header : Header) : State Header :=
  crash (reset (published header) 9)

theorem heightRollback_reachable (header : Header) : Reachable (heightRollback header) :=
  .step (.step (published_reachable header) (.reset _ 9 (by change 0 < 9; decide))) (.crash _)

theorem heightRollback_accepts_original (header : Header) :
    (reset (published header) 9).work.height = 9 ∧
    (heightRollback header).work.height = 0 ∧
    oldTag header ∈ (heightRollback header).exported ∧
    Matches (heightRollback header) (oldTag header) ⟨1, 1, header⟩ := by
  simp [heightRollback, Matches, oldTag, published, emit, checkpoint, first,
    reset, crash, allocate, initial]

-- Retention lists really admit aliases, not just distinct-record lists.
def aliases (header : Header) : State Header :=
  retain (published header) [⟨1, 1, header⟩, ⟨1, 1, header⟩]

theorem aliases_reachable (header : Header) : Reachable (aliases header) := by
  apply Reachable.step (published_reachable header)
  apply Step.retain
  intro a ha
  simpa [published, emit, checkpoint, first, allocate, initial] using ha

theorem aliases_accept_original (header : Header) :
    (aliases header).work.retained.length = 2 ∧
    Matches (aliases header) (oldTag header) ⟨1, 1, header⟩ := by
  simp [aliases, retain, Matches, oldTag, published, emit, checkpoint, first, allocate, initial]
end Callback

namespace Pool
open RetentionPool

def fullWithIntent : Image (Fin 4) (Fin 3) Nat :=
  { contents := fun p => p.val
    refs := fun r => some (r.castSucc, r.val)
    intent := some (3, 3) }

theorem fullWithIntent_coherent : Coherent fullWithIntent := by
  constructor
  · intro r p c hr
    simp [fullWithIntent] at hr
    rcases hr with ⟨rfl, rfl⟩
    rfl
  · intro p c hi
    simp [fullWithIntent] at hi
    rcases hi with ⟨rfl, rfl⟩
    rfl

theorem fullWithIntent_no_spare : ¬ ∃ p, Free fullWithIntent p := by
  rintro ⟨p, hf⟩
  by_cases hp : p.val < 3
  · let r : Fin 3 := ⟨p.val, hp⟩
    have he : r.castSucc = p := by apply Fin.ext; rfl
    exact hf.1 r p.val (by simp [fullWithIntent, he, r])
  · have he : p = 3 := by apply Fin.ext; change p.val = 3; omega
    subst p
    exact hf.2 3 rfl
end Pool

#print axioms Callback.all_future_exported_watermarks
#print axioms Callback.all_future_matches_same_birth
#print axioms Callback.heightRollback_reachable
#print axioms Callback.heightRollback_accepts_original
#print axioms Callback.aliases_reachable
#print axioms Callback.aliases_accept_original
#print axioms Pool.fullWithIntent_coherent
#print axioms Pool.fullWithIntent_no_spare
end BoundaryReview
