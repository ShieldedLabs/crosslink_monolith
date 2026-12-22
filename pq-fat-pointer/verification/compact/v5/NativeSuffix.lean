module
import all Init.Control.State
import all Init.Control.Option
public import NativeCollection

/-! Prefix locality of the one-slice reader. A saved prefix can be put
    back before replaying any successful back read. Conversely, success
    on the physical slice transfers to the split cursor precisely when
    it has not consumed part of the prefix. -/
@[expose] public section
namespace Compact.Portable.ReaderOpening
open FlatSpec FlatProtocol

set_option maxHeartbeats 1100000
variable {A B : Type}

structure Stable (c d : Cursor) : Prop where
  front : d.front = c.front
  sponge : d.sponge = c.sponge
  ground : d.ground = c.ground
  events : d.events = c.events
  back : d.back.length ≤ c.back.length

theorem Stable.trans {c d e : Cursor} (h : Stable c d) (g : Stable d e) : Stable c e :=
  ⟨g.front.trans h.front,g.sponge.trans h.sponge,g.ground.trans h.ground,
    g.events.trans h.events,g.back.trans h.back⟩

structure Suffix (pull : ReaderMerkle.Pull A) (walk : Walk A) : Prop where
  shrink : ∀ b a rest, pull.run b = some (a,rest) → rest.length ≤ b.length
  lift : ∀ c a d, walk.run c = some (a,d) → Stable c d ∧
    ∀ p : Bytes, pull.run (p ++ c.back.reverse) = some (a,p ++ d.back.reverse)
  recover : ∀ c (p : Bytes) a rest, pull.run (p ++ c.back.reverse) = some (a,rest) →
    p.length ≤ rest.length → ∃ d, walk.run c = some (a,d) ∧ rest = p ++ d.back.reverse

theorem Suffix.pure (a : A) : Suffix (pure a) (pure a) := by
  constructor
  · intro b x rest h
    simp at h
    rw [h.2]
  · intro c x d h
    simp at h
    rw [← h.1,← h.2]
    exact ⟨⟨rfl,rfl,rfl,rfl,Nat.le_refl _⟩,fun _ => rfl⟩
  · intro c p x rest h _
    simp at h
    rw [← h.1,← h.2]
    exact ⟨c,rfl,rfl⟩

theorem Suffix.bind {p : ReaderMerkle.Pull A} {w : Walk A}
    {f : A → ReaderMerkle.Pull B} {g : A → Walk B}
    (first : Suffix p w) (second : ∀ x, Suffix (f x) (g x)) :
    Suffix (p >>= f) (w >>= g) := by
  constructor
  · intro before y rest h
    cases eq : p.run before with
    | none => simp [eq] at h
    | some pair =>
      obtain ⟨x,middle⟩ := pair
      simp [eq] at h
      exact ((second x).shrink _ _ _ h).trans (first.shrink _ _ _ eq)
  · intro c y e h
    cases eq : w.run c with
    | none => simp [eq] at h
    | some pair =>
      obtain ⟨x,d⟩ := pair
      simp [eq] at h
      obtain ⟨st,one⟩ := first.lift _ _ _ eq
      obtain ⟨st',two⟩ := (second x).lift _ _ _ h
      exact ⟨st.trans st',fun lead => by simp [one lead,two lead]⟩
  · intro c lead y rest h fits
    cases eq : p.run (lead ++ c.back.reverse) with
    | none => simp [eq] at h
    | some pair =>
      obtain ⟨x,middle⟩ := pair
      simp [eq] at h
      obtain ⟨d,one,m⟩ := first.recover c lead _ _ eq (fits.trans ((second x).shrink _ _ _ h))
      rw [m] at h
      obtain ⟨e,two,r⟩ := (second x).recover d lead _ _ h fits
      exact ⟨e,by simp [one,two],r⟩

theorem Suffix.mapM {f : A → ReaderMerkle.Pull B} {g : A → Walk B}
    (step : ∀ x, Suffix (f x) (g x)) (xs : List A) :
    Suffix (xs.mapM f) (xs.mapM g) := by
  induction xs with
  | nil => exact Suffix.pure []
  | cons x xs ih =>
    rw [List.mapM_cons,List.mapM_cons]
    exact (step x).bind fun y => ih.bind fun ys => Suffix.pure (y::ys)

private theorem fail (c : Cursor) : (failure : Walk Unit).run c = none := rfl

private theorem back_lift (c : Cursor) (n : Nat) (fits : n ≤ c.back.length) (p : Bytes) :
    (ReaderLeaves.back n).run (p ++ c.back.reverse) =
      some ((c.back.take n).reverse,p ++ (c.back.drop n).reverse) := by
  change TapeCursor.cutBack _ _ = _
  have size : (c.back.take n).reverse.length = n := by simp [fits]
  conv_lhs => rw [← size]
  rw [TapeCursor.cut_back_iff]
  rw [List.append_assoc,← List.reverse_append,List.take_append_drop]

theorem back_exact (n : Nat) : Suffix (ReaderLeaves.back n) (takeBack n) := by
  constructor
  · intro p x rest h
    change TapeCursor.cutBack p n = some (x,rest) at h
    unfold TapeCursor.cutBack at h
    split at h
    · obtain ⟨_,rfl⟩ := Prod.mk.inj (Option.some.inj h)
      rw [List.length_take]
      omega
    · contradiction
  · intro c x d h
    by_cases fits : n ≤ c.back.length
    · simp [takeBack,guard,fits] at h
      rw [← h.1,← h.2]
      exact ⟨⟨rfl,rfl,rfl,rfl,by simp⟩,back_lift c n fits⟩
    · simp [takeBack,guard,fits,fail] at h
  · intro c p x rest h size
    have fits : n ≤ c.back.length := by
      change TapeCursor.cutBack _ _ = _ at h
      unfold TapeCursor.cutBack at h
      split at h
      · have eq := (Prod.mk.inj (Option.some.inj h)).2
        rw [← eq,List.length_take,List.length_append,List.length_reverse] at size
        simp only [List.length_append,List.length_reverse] at *
        omega
      · contradiction
    obtain ⟨token,remain⟩ := Prod.mk.inj (Option.some.inj (h.symm.trans (back_lift c n fits p)))
    exact ⟨{c with back := c.back.drop n},by simp [takeBack,guard,fits,token],remain⟩

end Compact.Portable.ReaderOpening
