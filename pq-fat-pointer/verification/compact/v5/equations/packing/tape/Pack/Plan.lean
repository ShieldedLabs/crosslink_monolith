module
public import GkrTape.Plan

@[expose] public section
namespace Compact.Portable.PackTape
open FlatSpec FlatProtocol FlatProtocol.Algebra NativeInitial
set_option maxHeartbeats 1500000
set_option maxRecDepth 3000

structure Data (g : Shape) where
  random : Point
  rounds : List Round
  slices : Point
  randomCount : random.length = 64
  roundCount : rounds.length = g.highLog
  sliceCount : slices.length = 64

def Data.events {g : Shape} (p : Data g) : List Event :=
  p.random.map Event.challenge ++ p.rounds.flatMap WhirTape.encode ++ p.slices.map Event.value

def part (g : Shape) : Walk Unit := do
  draw 64
  FlatProtocol.rounds g.highLog 2
  readScalars 64

def links (g : Shape) : Walk Unit := do
  draw (g.logCalls + 18)
  FlatProtocol.rounds g.logCalls 2
  readScalars 32
  draw 5
  readScalars g.groups
  draw 17

theorem parts (g : Shape) : RustGkrTape.packing g = (part g >>= fun _ => links g) := by
  simp only [RustGkrTape.packing,part,links,bind_assoc]

theorem front_segment {roots : WhirFlow.Roots} (g : Shape) : Segment roots (part g) := by
  unfold part
  refine (NativeInitial.draws 64).follow ?_
  refine (NativeInitial.rounds g.highLog 2).follow ?_
  exact NativeInitial.values 64

theorem link_segment {roots : WhirFlow.Roots} (g : Shape) : Segment roots (links g) := by
  unfold links
  refine (NativeInitial.draws (g.logCalls + 18)).follow ?_
  refine (NativeInitial.rounds g.logCalls 2).follow ?_
  refine (NativeInitial.values 32).follow ?_
  refine (NativeInitial.draws 5).follow ?_
  refine (NativeInitial.values g.groups).follow ?_
  exact NativeInitial.draws 17

theorem decompose (g : Shape) {c d : Cursor} (h : (part g).run c = some ((),d)) :
    ∃ p : Data g, WhirTape.Delta c d p.events := by
  unfold part at h
  obtain ⟨_,c₁,drawn,h⟩ := WhirTape.steps h
  obtain ⟨_,c₂,folded,read⟩ := WhirTape.steps h
  rw [TapeOod.draw_run] at drawn
  have sampleCursor := (Prod.mk.inj (Option.some.inj drawn)).2
  subst c₁
  obtain ⟨samples,len,first⟩ := WhirTape.draws 64 c
  obtain ⟨rs,count,mid⟩ := WhirTape.rounds_two folded
  obtain ⟨out,width,last⟩ := WhirTape.values read
  refine ⟨⟨samples,rs,out,len,count,width⟩,?_⟩
  exact (first.then_ mid).then_ last

structure Cut (g : Shape) (c last d : Cursor) (all : List Event) (p : Data g) (tail : List Event) : Prop where
  split : all = p.events ++ tail
  reached : ∀ roots, WhirFlow.Flow roots c p.events d
  clean : d.ground = none
  suffix : (links g).run d = some ((),last)
  continues : ∀ roots, WhirFlow.Flow roots d tail last

theorem prepare {g : Shape} {start c last : Cursor} {gkr : RustGkrTape.Data} {raw : Bytes}
    {all es : List Event} {t : ReaderNonce.T}
    (h : RustGkrTape.Cut g start last c all gkr es) (live : Live raw t c) :
    ∃ d p tail, Cut g c last d es p tail ∧ Pending raw d t p.events := by
  obtain ⟨_,d,firstRun,suffix⟩ := WhirTape.steps (parts g ▸ h.run)
  obtain ⟨p,delta⟩ := decompose g firstRun
  have first := fun roots => front_segment (roots := roots) g c d h.clear firstRun
  have read := fun roots => (first roots).emit delta
  have clean := (first (fun _ => [])).2
  have after := fun roots => link_segment (roots := roots) g d last clean suffix
  obtain ⟨⟨tail,flow⟩,_⟩ := after (fun _ => [])
  have split := List.append_cancel_left ((h.next (fun _ => [])).events.symm.trans (delta.then_ flow.events))
  exact ⟨d,p,tail,⟨split,read,clean,suffix,fun roots => (after roots).emit flow.events⟩,c,live,read⟩

end Compact.Portable.PackTape
