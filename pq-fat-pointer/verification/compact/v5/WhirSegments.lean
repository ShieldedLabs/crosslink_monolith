module
import all Init.Control.State
import all Init.Control.Option
public import WhirCapture

/-! Translate one complete physical segment into the independent equation
    reader's typed inputs. This does not assert that its equations hold. -/
@[expose] public section
namespace Compact.Portable.WhirTape
open FlatSpec FlatProtocol FlatProtocol.Algebra WhirReads WhirHost
set_option maxHeartbeats 1200000

def Segment (vs : List FlatProtocol.Level) (root : Bytes) (c d : Cursor) : Prop :=
  ∃ events, Delta c d events ∧ Tape Authorized vs root events

variable {v : FlatProtocol.Level} {vs : List FlatProtocol.Level} {root next : Bytes}
    {c a b f d : Cursor}

theorem advance (more : v.final = false) (depth : 0 < v.depth ∧ v.depth ≤ 64)
    (count : 0 < v.count)
    (round : (rounds v.folds 2).run c = some ((),a))
    (digest : (TapeOod.opening v.remaining).run a = some (next,b))
    (step : (visit v root).run b = some ((),f))
    (later : Segment vs next f d) : Segment (v::vs) root c d := by
  obtain ⟨rs,len,first⟩ := rounds_two round
  obtain ⟨zs,x,size,seen⟩ := opening digest
  obtain ⟨q,checked⟩ := capture depth count step
  obtain ⟨rest,tail,valid⟩ := later
  let chunk := payload q v rest
  let post := zs.map Event.challenge ++ .value x :: .nonce q.nonce :: chunk
  let read : Advance := ⟨next,zs,x,q,post,chunk⟩
  have inputs : read.Reads v (.digest next :: post) rest := by
    refine ⟨rfl,?_,checked.reads rest⟩
    rw [← size]
    exact parse_draws zs _
  have after : Delta b d (.nonce q.nonce :: chunk) := Eq.trans tail (checked.events rest)
  have middle : Delta a d (.digest next :: post) := by
    simpa only [post,List.cons_append,List.append_assoc,List.nil_append] using seen.then_ after
  have layers := parse_layer rs (.digest next :: post)
  rw [len] at layers
  exact ⟨_,first.then_ middle,.advance more layers inputs ⟨b,f,checked.checked⟩ valid⟩

theorem close (last : v.final = true) (depth : 0 < v.depth ∧ v.depth ≤ 64)
    (count : 0 < v.count)
    (round : (rounds v.folds 2).run c = some ((),a))
    (residual : (readScalars (2^v.remaining)).run a = some ((),b))
    (step : (visit v root).run b = some ((),f))
    (endgame : (rounds v.remaining 2).run f = some ((),d)) :
    Segment [v] root c d := by
  obtain ⟨rs,len,first⟩ := rounds_two round
  obtain ⟨ys,size,seen⟩ := values residual
  obtain ⟨q,checked⟩ := capture depth count step
  obtain ⟨ts,number,tail⟩ := rounds_two endgame
  let rest := ts.flatMap encode
  let chunk := payload q v rest
  let post := ys.map Event.value ++ .nonce q.nonce :: chunk
  let read : Close := ⟨ys,q,chunk,rest,ts⟩
  have inputs : read.Reads v post := by
    refine ⟨?_,checked.reads rest,?_⟩
    · rw [← size]
      exact parse_values ys _
    · simpa only [number,List.append_nil] using parse_layer ts []
  have after : Delta b d (.nonce q.nonce :: chunk) := Eq.trans tail (checked.events rest)
  have layers := parse_layer rs post
  rw [len] at layers
  exact ⟨_,first.then_ (seen.then_ after),.close last layers inputs ⟨b,f,checked.checked⟩⟩

end Compact.Portable.WhirTape
