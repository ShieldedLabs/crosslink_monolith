module
import all Init.Control.State
import all Init.Control.Option
import all ReaderSamples
public import NativeOpening

/-!
Mirror the short phase trait implementation in engine/src/flat/v5.rs.
Every method up to Merkle authentication uses the translated operation,
including the one-iteration Intro loop. Shape and nonce errors retain their
source state. Error payload conversion and the Merkle call remain explicit.
-/
@[expose] public section
namespace Compact.Portable.NativeHandoff
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol ReaderNonce ReaderTranscript RustNonce
set_option maxHeartbeats 1100000
set_option maxRecDepth 1900

variable {E : Type}

/-- Only error formatting and the open call are parameters. -/
structure Hooks (E : Type) where
  error : TranscriptVerifierError → E
  geometry : RustGeometry.PositionError → E
  «open» : T → Root → Usize → PositionLoop.Buffer → Usize → Usize →
    Result (core.result.Result Unit E × T)

def carry {A F : Type} (f : F → E) (r : Result (core.result.Result A F × T)) :
    Result (core.result.Result A E × T) := do
  let (x,u) ← r
  match x with
  | .Err e => ok (.Err (f e),u)
  | .Ok y => ok (.Ok y,u)

def reader (h : Hooks E) : RustPhase.Reader T E Root PositionLoop.Buffer where
  rounds t n w := carry h.error (RustIntro.rounds FrontReader.introReader t n w)
  values t n := carry h.error (FrontReader.introReader.values t n)
  block t n := carry h.error (RustRoster.read_ood FrontReader.openingReader t n)
  nonce t bits := carry h.error (transcript.Transcript.grind_check t bits)
  positions t d n := carry h.geometry (RustGeometry.positions NativePositions.adapter t d n)
  draw_one t := RustIntro.draw FrontReader.introReader t 1#usize
  «open» := h.«open»

/-- The Rust helper draw(t,1) is the one translated sample used by
    the saved checked-opening controller. -/
theorem draw_one (h : Hooks E) (t : T) :
    (reader h).draw_one t = FrontReader.openingReader.draw t := by
  simp only [reader,IntroPlan.draw_eq]
  change IntroPlan.draws _ 1 t = _
  simp [IntroPlan.draws,FrontReader.introReader]

/-- Specialize to native errors. With the identity conversion the
    generalized adapter agrees with the previously isolated controller. -/
theorem native (h : Hooks TranscriptVerifierError) (raw : h.error = id) :
    reader h = ReadStore.withNativeOpening (reader h) h.geometry := by
  have one : (reader h).draw_one = FrontReader.openingReader.draw := funext (draw_one h)
  have grind : (reader h).nonce = transcript.Transcript.grind_check := by
    funext t b
    simp only [reader,carry,raw]
    conv => rhs; rw [← Aeneas.Std.bind_pure (transcript.Transcript.grind_check t b)]
    apply congrArg (Aeneas.Std.bind _)
    funext z
    rcases z with ⟨(_|_),_⟩ <;> rfl
  have same : (reader h).positions =
      (ReadStore.withNativeOpening (reader h) h.geometry).positions := by
    funext t d n
    simp only [ReadStore.withNativeOpening,reader,carry]
    apply congrArg (Aeneas.Std.bind _)
    funext z
    rcases z with ⟨(_|_),_⟩ <;> rfl
  rw [ReadStore.withNativeOpening,← grind]
  conv => rhs; arg 5; change (ReadStore.withNativeOpening (reader h) h.geometry).positions; rw [← same]
  conv => rhs; arg 6; change FrontReader.openingReader.draw; rw [← one]

/-- Reference prefix, stopping before openRows. -/
def prepare (v : FlatProtocol.Level) : Walk (List Nat) := do
  grind
  let qs ← FlatProtocol.positions v
  if v.final then pure () else draw 1
  return qs

private def endAt (last : Bool) (c : Cursor) : Cursor :=
  if last then c else TapeOod.advance c

private theorem optional (last : Bool) (left : Nat) (t : T) (c : Cursor)
    (s : FrontReader.State t c) (room : TapeSchedule.Ready left c)
    (clean : t.sponge.ground = none) :
    ∃ u, (if last then ok t else RustIntro.draw FrontReader.introReader t 1#usize) = ok u ∧
      FrontReader.State u (endAt last c) ∧ FrontReader.Kept t u ∧
      TapeSchedule.Ready left (endAt last c) ∧ u.sponge.ground = none ∧
      (endAt last c).front = c.front ∧ ReadStore.Move c (endAt last c) := by
  cases last with
  | true => exact ⟨t,rfl,s,.refl _,room,clean,rfl,.refl _⟩
  | false =>
    obtain ⟨⟨x,u⟩,eq,step,next,fixed⟩ := found (FrontReader.sample t c s)
    have a := ReaderTranscript.once t c s.window
    rw [eq,spec_ok] at a
    refine ⟨u,?_,next,fixed,⟨room.budget,room.fits,rfl⟩,a.2.1,rfl,ReadStore.draw_one c _ _ step⟩
    rw [IntroPlan.draw_eq]
    change IntroPlan.draws _ 1 t = _
    simp [IntroPlan.draws,FrontReader.introReader,FrontReader.openingReader,eq]

/-- At the hand-off the entire position list, in order and with
    multiplicities, is the one returned by the independent reader. -/
structure Before (v : FlatProtocol.Level) (left : Nat) (t : T) (c : Cursor)
    (qs : PositionLoop.Buffer) (u : T) (z : Cursor) : Prop where
  run : (prepare v).run c = some (PositionLoop.indices qs,z)
  state : FrontReader.State u z
  kept : FrontReader.Kept t u
  ready : TapeSchedule.Ready left z
  clear : u.sponge.ground = none
  move : ReadStore.Move c z
  front : z.front = c.front.drop 24
  size : qs.val.length = v.count
  storage : 8 * qs.val.length ≤ 1808
  range : ∀ i ∈ PositionLoop.indices qs, i < 2^v.depth

theorem Before.paths {v : FlatProtocol.Level} {left : Nat} {t u : T} {c z : Cursor}
    {qs : PositionLoop.Buffer} {tail : Bytes}
    (h : Before v left t c qs u z) (state : FrontReader.State t c)
    (saved : ReadStore.Paths tail t c) : ReadStore.Paths tail u z :=
  h.move.keep state.window h.state.window (congrArg (fun xs => xs.val.map ReadStore.opening) h.kept.openings.symm) saved

/-- The controller either returns the exact nonce error or delegates to
    the unmodified callback with this root and the designated widths.
    This equality preserves all callback effects, even machine failures. -/
def Handoff (h : Hooks E) (v : FlatProtocol.Level) (left : Nat) (t : T) (c : Cursor)
    (root : Root) (d w p : Usize) (result : Result (core.result.Result Unit E × T)) : Prop :=
  (∃ e u, transcript.Transcript.grind_check t 17#u32 = ok (.Err e,u) ∧
    (prepare v).run c = none ∧ result = ok (.Err (h.error e),u)) ∨
  ∃ qs u z, Before v left t c qs u z ∧ result = h.«open» u root d qs w p

theorem reduce (h : Hooks E) (g : Shape) (small : g.mu ≤ 30)
    (v : FlatProtocol.Level) (member : v ∈ levels g)
    (d n : Usize) (hd : d.val = v.depth) (hn : n.val = v.count)
    (w p : Usize) (root : Root) (t : T) (c : Cursor) (left : Nat)
    (s : FrontReader.State t c) (q : TapeSchedule.Ready (24+left) c)
    (checked : t.checked = true) :
    Handoff h v left t c root d w p
      (RustPhase.opening (reader h) t root d n w p v.final) := by
  obtain ⟨⟨status,a⟩,eq,post⟩ := found (FrontReader.nonce t c left s q checked)
  cases status with
  | Err e =>
    change grind.run c = none at post
    exact .inl ⟨e,a,eq,by simp [prepare,post],
      by simp only [RustPhase.opening,reader,carry,eq,bind_ok,uncurry_apply_pair]⟩
  | Ok x =>
    obtain ⟨b,run,mid,kept,budget⟩ := post
    obtain ⟨⟨k,u⟩,ep,qs,hq,ex,cap,clear,ready⟩ :=
      found (NativePositions.supported g small v member d n hd hn a b mid)
    dsimp only at hq
    subst k
    obtain ⟨r,er,sr,kr,rr,cr,fr,mr⟩ := optional v.final left u _ ex.state (ready left budget) clear
    refine .inr ⟨qs,r,_,⟨?_,sr,kept.trans (ex.kept.trans kr),rr,cr,?_,?_,ex.size,cap,ex.range⟩,?_⟩
    · cases last : v.final <;>
        simp [prepare,run,ex.run,last,TapeOod.draw_run,TapeOod.draws,endAt]
    · exact ((ReadStore.nonce_one c () b run).trans (ReadStore.queries v b _ _ ex.run)).trans mr
    · exact fr.trans ((NativePositions.after_shape v b).1.trans (FrontReader.grind_bytes run).1)
    · simp only [RustPhase.opening,reader,carry,eq,ep,bind_ok,uncurry_apply_pair,er]

theorem signers (h : Hooks E) (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024)
    (v : FlatProtocol.Level) (member : v ∈ levels (shape k))
    (d n : Usize) (hd : d.val = v.depth) (hn : n.val = v.count)
    (w p : Usize) (root : Root) (t : T) (c : Cursor) (left : Nat)
    (s : FrontReader.State t c) (q : TapeSchedule.Ready (24+left) c)
    (checked : t.checked = true) :
    Handoff h v left t c root d w p
      (RustPhase.opening (reader h) t root d n w p v.final) :=
  reduce h (shape k) (ReaderLevel.signer_bounds k lo hi).1.2 v member d n hd hn
    w p root t c left s q checked

end Compact.Portable.NativeHandoff
