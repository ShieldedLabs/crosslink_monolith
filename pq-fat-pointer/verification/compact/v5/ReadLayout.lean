module
public import ReadCompare

/-!
A view of the actual vectors stored by the native verifier. All limbs are
unsigned machine words and each sibling retains exactly 32 bytes.
-/
@[expose] public section
namespace Compact.Portable.ReadStore
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol RustNonce
set_option maxHeartbeats 640000

def path (p : Path) : MerkleFrontier.Path :=
  ⟨p.leaf_index.val, p.leaf.val.map (·.val), p.siblings.val.map rootBytes⟩

def opening (ps : Vec Path) : List MerkleFrontier.Path :=
  ps.val.map path

structure Contents where
  scalars : List Scalar
  openings : List (List MerkleFrontier.Path)

def view (r : Read) : Contents :=
  ⟨r.scalars.val.map ReaderNonce.scalar,r.openings.val.map opening⟩

private theorem map_inj {A B : Type} {f : A → B} (hi : Function.Injective f) :
    Function.Injective (List.map f) := by
  intro xs
  induction xs with
  | nil => rintro (_|⟨b,bs⟩) <;> simp
  | cons a rest ih =>
    rintro (_|⟨b,bs⟩)
    · simp
    · intro eq
      obtain ⟨h1,h2⟩ := List.cons.inj eq
      rw [hi h1, ih h2]

theorem root_inj : Function.Injective rootBytes := by
  have recover (x : Root) : (rootBytes x).map (fun b => (⟨b.toBitVec⟩ : U8)) = x.val := by
    simp [rootBytes,Function.comp_def]
  intro p q h
  apply Aeneas.Std.Array.ext
  rw [← recover p,h,recover]

theorem word_inj : Function.Injective (fun x : U64 => x.val) :=
  fun _ _ h => UScalar.eq_of_val_eq h

theorem path_inj : Function.Injective path := by
  rintro ⟨i,ws,ds⟩ ⟨j,xs,es⟩ h
  simp only [path,MerkleFrontier.Path.mk.injEq] at h
  have hw := alloc.vec.Vec.ext ws xs (map_inj word_inj h.2.1)
  have hd := alloc.vec.Vec.ext ds es (map_inj root_inj h.2.2)
  rw [word_inj h.1, hw, hd]

theorem scalar_inj : Function.Injective ReaderNonce.scalar := by
  rintro ⟨a,b,c⟩ ⟨x,y,z⟩ h
  have expand (a b c : U64) : ReaderNonce.scalar ⟨a,b,c⟩ =
      a.val + 2^64 * (b.val + 2^64 * c.val) := by
    simp only [ReaderNonce.scalar,ReaderNonce.limbs,TapeDigest.triple,TapeScalar.pack,
      Nat.mul_add,← Nat.mul_assoc,Nat.add_assoc]
    rfl
  have separate (a x : U64) (s t : Nat)
      (eq : a.val + 2^64 * s = x.val + 2^64 * t) : a = x ∧ s = t := by
    have ha : a.val < 2^64 := by scalar_tac
    have hx : x.val < 2^64 := by scalar_tac
    have hx' := congrArg (· % (2^64 : Nat)) eq
    simp only [Nat.add_mul_mod_self_left,Nat.mod_eq_of_lt ha,Nat.mod_eq_of_lt hx] at hx'
    have hax := word_inj hx'
    subst x
    exact ⟨rfl,Nat.eq_of_mul_eq_mul_left (by decide : 0 < 2^64) (Nat.add_left_cancel eq)⟩
  rw [expand,expand] at h
  obtain ⟨hx,h⟩ := separate a x _ _ h
  obtain ⟨hy,hz⟩ := separate b y _ _ h
  rw [hx,hy,word_inj hz]

theorem opening_inj : Function.Injective opening :=
  fun x y h => alloc.vec.Vec.ext x y (map_inj path_inj h)

theorem view_inj : Function.Injective view := by
  rintro ⟨s,o⟩ ⟨t,p⟩ h
  obtain ⟨a,b⟩ := Contents.mk.inj h
  have hs := alloc.vec.Vec.ext s t (map_inj scalar_inj a)
  have ho := alloc.vec.Vec.ext o p (map_inj opening_inj b)
  rw [hs,ho]

theorem comparison (x y : Read) :
    transcript.Read.Insts.CoreCmpPartialEqRead.eq x y ⦃ b => b = true ↔ view x = view y ⦄ := by
  apply spec_mono (records x y)
  intro b hb
  rw [hb]
  exact ⟨congrArg view,fun e => view_inj e⟩

end Compact.Portable.ReadStore
