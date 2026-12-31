module
public import ReadPreserve
public import FrontNonce
public import NativePositions

/-! Connect the native front operations to the replay of stored paths. -/
@[expose] public section
namespace Compact.Portable.ReadStore
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol ReaderNonce RustNonce

theorem prelude_paths (g : Shape) (fits : IntroRoute.Fits g)
    (p : Slice U8) (iv seed : Root) (n : Usize) (hn : n.val = g.mu) (mode : Bool) :
    FrontReader.prelude g fits p iv seed n mode ⦃ out =>
      FrontReader.PreludeExit g iv seed p mode out ∧
      match out.1 with
      | .Err _ => True
      | .Ok _ => ∃ z, FrontReader.State out.2 z ∧ Paths (bytes p) out.2 z ⦄ := by
  apply spec_mono (FrontReader.prelude_exact g fits p iv seed n hn mode)
  rintro ⟨status,t⟩ h
  refine ⟨h,?_⟩
  cases status with
  | Err e => trivial
  | Ok d =>
    obtain ⟨z,run,st,_,empty,_⟩ := h
    exact ⟨z,st,after_prelude g p iv seed mode run st empty⟩

theorem grind_paths (tail : Bytes) (t : T) (c : Cursor) (left : Nat)
    (s : FrontReader.State t c) (q : TapeSchedule.Ready (24+left) c)
    (enabled : t.checked = true) (paths : Paths tail t c) :
    transcript.Transcript.grind_check t 17#u32 ⦃ out =>
      match out.1 with
      | .Err _ => grind.run c = none
      | .Ok _ => ∃ z, grind.run c = some ((),z) ∧
          FrontReader.State out.2 z ∧ FrontReader.Kept t out.2 ∧
          (left ≤ z.front.length ∨ z.back = []) ∧ Paths tail out.2 z ⦄ := by
  apply spec_mono (FrontReader.nonce t c left s q enabled)
  rintro ⟨status,u⟩ h
  cases status with
  | Err e => exact h
  | Ok v =>
    obtain ⟨z,run,st,k,room⟩ := h
    refine ⟨z,run,st,k,room,(nonce_one c () z run).keep s.window st.window ?_ paths⟩
    exact congrArg (fun x => x.val.map opening) k.openings.symm

theorem position_paths {tail : Bytes} {t u : T} {c : Cursor} {v : FlatProtocol.Level}
    {qs : PositionLoop.Buffer} (s : FrontReader.State t c)
    (q : NativePositions.Exact t c v qs u) (p : Paths tail t c) :
    Paths tail u (NativePositions.after v c) :=
  (queries v c _ _ q.run).keep s.window q.state.window
    (congrArg (fun x => x.val.map opening) q.kept.openings.symm) p

end Compact.Portable.ReadStore
