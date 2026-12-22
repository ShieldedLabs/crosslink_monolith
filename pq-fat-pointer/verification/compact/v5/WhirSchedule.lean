module
import all Init.Control.State
import all Init.Control.Option
import all TapeSchedule
import all WhirCorrespondence
public import WhirSegments
public import WhirSkip

/-! Every supported complete read splits into a path-free constraint
    prefix and exactly the WHIR levels that the independent reader expects.
    The final opening uses extension rows because it cannot be level zero. -/
@[expose] public section
namespace Compact.Portable.WhirTape
open FlatSpec FlatProtocol WhirHost
open TapeSchedule (levelsWalk)
set_option maxHeartbeats 1500000
set_option maxRecDepth 2100

private theorem post (v : FlatProtocol.Level) (root : Bytes) (more : v.final = false) :
    TapeSchedule.post v root = visit v root := by
  simp [TapeSchedule.post,visit,waitForMix,more]

private theorem end_level (v : FlatProtocol.Level) (root : Bytes)
    (last : v.final = true) (narrow : (v.folds == 6) = false) :
    levelsWalk TapeOod.opening [v] root = (do
      rounds v.folds 2
      readScalars (2^v.remaining)
      visit v root
      rounds v.remaining 2
      levelsWalk TapeOod.opening [] root) := by
  rw [TapeSchedule.levels_cons]
  simp only [last,ite_true,visit,waitForMix,narrow,bind_assoc,pure_bind]

theorem suffix (g : Shape) (range : 18 ≤ g.mu ∧ g.mu ≤ 30)
    (vs : List FlatProtocol.Level) (i : Nat) (atIndex : (levels g).drop i = vs)
    (inRange : i < (queries g.mu).length)
    (root : Bytes) (c d : Cursor)
    (run : (levelsWalk TapeOod.opening vs root).run c = some ((),d)) :
    Segment vs root c d := by
  have total : (levels g).length = (queries g.mu).length := by simp [levels]
  have number := (ReaderLevel.query_bounds _ range).1
  induction vs generalizing i root c with
  | nil =>
    have empty := congrArg List.length atIndex
    rw [List.length_drop,total,List.length_nil] at empty
    omega
  | cons v vs ih =>
    obtain ⟨hv,tail⟩ := WhirHost.split_level atIndex
    obtain ⟨low,high,count,_⟩ := PositionRoute.level_bounds g range.2 v (List.mem_of_getElem? hv)
    have depth : 0 < v.depth ∧ v.depth ≤ 64 := ⟨low,by omega⟩
    obtain ⟨folds,_,_,_,ending⟩ := WhirDispatch.profile g i v hv
    cases last : v.final with
    | false =>
      have next : i+1 < (queries g.mu).length := by
        have neq : i+1 ≠ (queries g.mu).length := by
          intro eq
          simp [eq,last] at ending
        omega
      rw [TapeSchedule.levels_cons] at run
      simp only [last,Bool.false_eq_true,ite_false,post v root last] at run
      obtain ⟨_,a,round,later⟩ := steps run
      obtain ⟨nextRoot,b,digest,later⟩ := steps later
      obtain ⟨_,f,step,rest⟩ := steps later
      exact advance last depth count round digest step (ih (i+1) tail next nextRoot f rest)
    | true =>
      have eq : i+1 = (queries g.mu).length := by simpa [last] using ending.symm
      have ni : i ≠ 0 := by omega
      have narrow : (v.folds == 6) = false := by simp [folds,ni]
      have nil : vs = [] := by rw [←tail,eq,←total,List.drop_length]
      rw [nil] at run ⊢
      rw [end_level v root last narrow] at run
      obtain ⟨_,a,round,later⟩ := steps run
      obtain ⟨_,b,residual,later⟩ := steps later
      obtain ⟨_,f,step,later⟩ := steps later
      obtain ⟨_,e,endgame,finish⟩ := steps later
      have done : e = d := by simpa [levelsWalk] using finish
      subst e
      exact close last depth count round residual step endgame

structure Starts (g : Shape) (c : Cursor) (root : Bytes) (earlier : List Event) : Prop where
  read : ∃ b d, (TapeOod.opening g.mu).run c = some (root,b) ∧
    (TapeSchedule.body g).run b = some ((),d) ∧ earlier = d.events.reverse
  first : ∃ es, earlier = .digest root :: es
  noPaths : earlier.flatMap ReadStore.metadata = []

theorem split (g : Shape) (range : 18 ≤ g.mu ∧ g.mu ≤ 30) (c d : Cursor)
    (fresh : c.events = []) (run : (schedule g).run c = some ((),d)) :
    ∃ root earlier events, d.events.reverse = earlier ++ events ∧
      Starts g c root earlier ∧ Tape Authorized (levels g) root events := by
  rw [← TapeSchedule.route_reference,TapeSchedule.route] at run
  obtain ⟨root,b,entry,later⟩ := steps run
  obtain ⟨_,a,body,rest⟩ := steps later
  have length := (ReaderLevel.query_bounds _ range).1
  obtain ⟨es,eq,tape⟩ := suffix g range _ 0 (List.drop_zero) (by omega) root a d rest
  obtain ⟨rest,middle,skip⟩ := clean_body g body
  unfold Delta at middle
  refine ⟨root,a.events.reverse,es,eq,⟨⟨b,a,entry,body,rfl⟩,?_,?_⟩,tape⟩
  · obtain ⟨zs,x,_,digest⟩ := opening entry
    unfold Delta at digest
    rw [middle,digest,fresh,List.reverse_nil,List.nil_append,List.cons_append]
    exact ⟨_,rfl⟩
  · rw [middle,List.flatMap_append,skip,List.append_nil,clean_opening entry,fresh]; rfl

end Compact.Portable.WhirTape
