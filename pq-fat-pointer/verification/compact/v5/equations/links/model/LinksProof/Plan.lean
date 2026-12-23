module
public import Pack.Plan
public import GkrTape.Reference
@[expose] public section
namespace Compact.Portable.LinkTape
open FlatSpec FlatProtocol
open FlatProtocol.Algebra (Point Round)
open NativeInitial
set_option maxHeartbeats 1800000
set_option maxRecDepth 3100

structure Data (g : Shape) where
  selector : Point
  columns : Point
  rounds : List Round
  last : Point
  point : Point
  values : Point
  ring : Point
  nselector : selector.length = g.logCalls
  ncolumns : columns.length = 18
  nrounds : rounds.length = g.logCalls
  nlast : last.length = 32
  npoint : point.length = 5
  nvalues : values.length = g.groups
  nring : ring.length = 17

def Data.front {g : Shape} (d : Data g) : List Event :=
  d.selector.map Event.challenge ++ d.columns.map Event.challenge ++
    d.rounds.flatMap WhirTape.encode ++ d.last.map Event.value ++ d.point.map Event.challenge

def Data.events {g : Shape} (d : Data g) : List Event :=
  d.front ++ d.values.map Event.value ++ d.ring.map Event.challenge

theorem extract {g : Shape} {c last : Cursor} (h : (PackTape.links g).run c = some ((),last)) :
    ∃ data : Data g, WhirTape.Delta c last data.events := by
  unfold PackTape.links at h
  obtain ⟨_,c₁,sel,h⟩ := WhirTape.steps h
  obtain ⟨_,_,rounds,h⟩ := WhirTape.steps h
  obtain ⟨_,c₃,v,h⟩ := WhirTape.steps h
  obtain ⟨_,c₄,q,h⟩ := WhirTape.steps h
  obtain ⟨_,c₅,s,ring⟩ := WhirTape.steps h
  rw [TapeOod.draw_run] at sel q ring
  have cfg₁ := (Prod.mk.inj (Option.some.inj sel)).2
  have cfg₄ := (Prod.mk.inj (Option.some.inj q)).2
  have tail := (Prod.mk.inj (Option.some.inj ring)).2
  subst c₁ c₄ last
  obtain ⟨sc,length,selector⟩ := WhirTape.draws (g.logCalls+18) c
  obtain ⟨rs,nrs,msg⟩ := WhirTape.rounds_two rounds
  obtain ⟨last,nlast,read⟩ := WhirTape.values v
  obtain ⟨bits,npoint,query⟩ := WhirTape.draws 5 c₃
  obtain ⟨vals,nvalues,openings⟩ := WhirTape.values s
  obtain ⟨draws,nring,toRing⟩ := WhirTape.draws 17 c₅
  let xs := sc.take g.logCalls
  let ys := sc.drop g.logCalls
  have nx : xs.length = g.logCalls := by simp [xs,length]
  have ny : ys.length = 18 := by simp [ys,length]
  let d : Data g := ⟨xs,ys,rs,last,bits,vals,draws,nx,ny,nrs,nlast,npoint,nvalues,nring⟩
  refine ⟨d,?_⟩
  have ordered := (((((selector.then_ msg).then_ read).then_ query).then_ openings).then_ toRing)
  have split : xs.map Event.challenge ++ ys.map Event.challenge = sc.map Event.challenge := by
    rw [← List.map_append]
    simp [xs,ys]
  unfold Data.events Data.front
  dsimp only [d]
  rw [split]
  exact ordered

theorem prepare {g : Shape} {start c last : Cursor} {packed : PackTape.Data g} {raw : Bytes}
    {all es : List Event} {t : ReaderNonce.T}
    (h : PackTape.Cut g start last c all packed es) (pending : Pending raw last t es) :
    ∃ d : Data g, es = d.events ∧ Pending raw last t d.events := by
  obtain ⟨d,words⟩ := extract h.suffix
  have same : es = d.events :=
    List.append_cancel_left ((h.continues (fun _ => [])).events.symm.trans words)
  exact ⟨d,same,same ▸ pending⟩

end Compact.Portable.LinkTape
