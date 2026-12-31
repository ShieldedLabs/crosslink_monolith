module
import all Init.Control.State
import all Init.Control.Option
public import FrontIntro

/-!
On the native transcript the front and back share one physical slice.
A front step changes the scalar accounting and leaves the replay of
previously stored paths unchanged. The property composes under bind.
-/
@[expose] public section
namespace Compact.Portable.ReadStore
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol ReaderNonce ReaderTranscript RustNonce
set_option maxHeartbeats 860000

theorem saved_append (a b : List Event) :
    saved (a ++ b) = (do
      let xs ← saved a
      let ys ← saved b
      pure (xs ++ ys)) := by
  induction a with
  | nil => simp [saved]
  | cons e a ih =>
    cases e <;> simp [saved,ih,bind_assoc]

def used (c : Cursor) := (c.events.reverse.map consumed).sum

/-- The initial bytes removed by front reads can be restored before
    checking the complete stored sequence of openings from the back. -/
def Paths (tail : Bytes) (t : T) (c : Cursor) : Prop :=
  ∃ front, (saved c.events.reverse).run tail =
    some ((view t.read).openings,front ++ bytes t.proof) ∧ front.length = used c

theorem Paths.start (g : Shape) (iv seed : Root) (p : Slice U8) (checked : Bool) :
    transcript.Transcript.new p iv seed checked ⦃ t =>
      Paths (bytes p) t (initial g iv seed p) ⦄ := by
  apply spec_mono (ReaderTranscript.start p iv seed checked)
  rintro t ⟨eq,_,_,_,empty,_⟩
  refine ⟨[],?_,rfl⟩
  simp [view,initial,TapeOod.initial,empty,eq,saved]

theorem Paths.done {tail : Bytes} {t : T} {c : Cursor} (store : Paths tail t c)
    (scalars : Tracks t c) (empty : bytes t.proof = []) :
    capture tail c.events.reverse = some (view t.read) := by
  obtain ⟨front,run,size⟩ := store
  rw [empty,List.append_nil] at run
  unfold used at size
  unfold Tracks at scalars
  simp [capture,run,size,← scalars]

structure Move (c d : Cursor) : Prop where
  unread : ∃ lead : Bytes, c.front = lead ++ d.front
  back : d.back = c.back
  size : used c + c.front.length = used d + d.front.length
  same : saved d.events.reverse = saved c.events.reverse

theorem Move.refl (c : Cursor) : Move c c :=
  ⟨⟨[],rfl⟩,rfl,rfl,rfl⟩

theorem Move.trans {c d e : Cursor} (x : Move c d) (y : Move d e) : Move c e := by
  obtain ⟨a,p⟩ := x.unread
  obtain ⟨b,q⟩ := y.unread
  exact ⟨⟨a++b,by rw [p,q,List.append_assoc]⟩,y.back.trans x.back,
    x.size.trans y.size,y.same.trans x.same⟩

theorem Move.keep {tail : Bytes} {t u : T} {c d : Cursor} (h : Move c d)
    (before : Window t c) (after : Window u d) (same : (view t.read).openings = (view u.read).openings)
    (seen : Paths tail t c) : Paths tail u d := by
  obtain ⟨xs,step⟩ := h.unread
  obtain ⟨p,init,n⟩ := seen
  refine ⟨p++xs,?_,?_⟩
  · rw [h.same,init,before.unread,after.unread,step,h.back]
    simp [same,List.append_assoc]
  · have sz := h.size
    simp only [step,List.length_append] at sz ⊢
    omega

def Front {α : Type} (w : Walk α) : Prop :=
  ∀ c a d, w.run c = some (a,d) → Move c d

variable {α β : Type}

theorem returned (a : α) : Front (pure a) := by
  intro c x d h
  simp at h
  rw [← h.2]
  exact Move.refl _

theorem Front.bind {f : Walk α} {g : α → Walk β} (first : Front f) (second : ∀ a, Front (g a)) :
    Front (f >>= g) := by
  intro c b e h
  cases eq : f.run c with
  | none => simp [eq] at h
  | some p =>
    obtain ⟨a,d⟩ := p
    simp [eq] at h
    exact (first c a d eq).trans (second a d b e h)

private theorem one (c d : Cursor) (e : Event)
    (ignore : metadata e = []) (events : d.events = e :: c.events)
    (size : consumed e ≤ c.front.length)
    (advance : d.front = c.front.drop (consumed e)) (back : d.back = c.back) :
    Move c d := by
  refine ⟨⟨c.front.take (consumed e),by rw [advance,List.take_append_drop]⟩,back,?_,?_⟩
  · simp only [used,events,List.reverse_cons,List.map_append,List.sum_append,List.map_cons,
      List.map_nil,List.sum_cons,List.sum_nil,advance,List.length_drop]
    omega
  · rw [events,List.reverse_cons,saved_append]
    cases e <;> simp [metadata,saved] at ignore ⊢

theorem draw_one : Front challenge := by
  intro c x d h
  simp [challenge] at h
  rw [← h.2]
  refine one _ _ (.challenge x) rfl ?_ (Nat.zero_le _) rfl rfl
  rw [← h.1]

private theorem fail (c : Cursor) : (failure : Walk Unit).run c = none := rfl

theorem scalar_one : Front readScalar := by
  intro c a d h
  by_cases fits : 24 ≤ c.front.length
  · simp [readScalar,takeFront,guard,fits] at h
    subst d
    exact one c _ (.value _) rfl rfl fits rfl rfl
  · simp [readScalar,takeFront,guard,fits,fail] at h

theorem root_one : Front readRoot := by
  intro c a d h
  by_cases fits : 32 ≤ c.front.length
  · simp [readRoot,takeFront,guard,fits] at h
    rw [← h.2]
    exact one c _ (.digest _) rfl rfl fits rfl rfl
  · simp [readRoot,takeFront,guard,fits,fail] at h

theorem nonce_one : Front grind := by
  intro c a d h
  by_cases fits : 24 ≤ c.front.length
  · simp [grind,takeFront,guard,fits] at h
    split at h <;> simp [fail] at h
    split at h <;> simp [fail] at h
    subst d
    exact one c _ (.nonce _) rfl rfl fits rfl rfl
  · simp [grind,takeFront,guard,fits,fail] at h

end Compact.Portable.ReadStore
