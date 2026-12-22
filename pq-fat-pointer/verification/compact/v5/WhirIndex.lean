module
import all Init.Control.State
import all Init.Control.Option
import all NativePositions
import all TapeBufferReader
public import WhirReady
public import WhirConsumed

/-! The same sequence of actual challenges produces the same exact list
    of query indices, even with repeated positions and a partial last draw.
    No random-oracle property enters the argument. -/
@[expose] public section
namespace Compact.Portable.WhirFlow
open FlatSpec FlatProtocol WhirTape WhirReads
set_option maxHeartbeats 1100000

def chunks (depth cap : Nat) : List Scalar → List Nat → List Nat
  | [], out => out
  | x::xs, out => chunks depth cap xs
      (out ++ PositionBits.indices x depth (min (192/depth) (cap - out.length)))

private theorem computed (depth cap : Nat) (is acc : List Nat) {c d : Cursor} {qs : List Nat}
    (play : (PositionBits.bounded challenge (NativePositions.part depth)
      depth cap is acc).run c = some (qs,d)) :
    ∃ xs : List Scalar, Delta c d (xs.map Event.challenge) ∧ qs = chunks depth cap xs acc := by
  induction is generalizing c acc with
  | nil =>
    simp only [PositionBits.bounded,StateT.run_pure] at play
    obtain ⟨rfl,rfl⟩ := play
    exact ⟨[],by simp [Delta],rfl⟩
  | cons i is ih =>
    have step : ∃ x, challenge.run c = some (x,TapeOod.advance c) ∧
        (TapeOod.advance c).events = .challenge x :: c.events := ⟨_,rfl,rfl⟩
    obtain ⟨x,read,logged⟩ := step
    simp only [PositionBits.bounded,NativePositions.part,pure_bind,StateT.run_bind,
      read,Option.bind_eq_bind,Option.bind] at play
    obtain ⟨xs,tail,answer⟩ := ih _ play
    exact ⟨x::xs,(Delta.one logged).then_ tail,answer⟩

theorem responds {v : FlatProtocol.Level} (depth : 0 < v.depth ∧ v.depth ≤ 64)
    {c d : Cursor} {qs : List Nat} {xs : List Scalar}
    (play : (FlatProtocol.positions v).run c = some (qs,d))
    (events : Delta c d (xs.map Event.challenge)) :
    qs = chunks v.depth v.count xs [] := by
  rw [NativePositions.schedule v depth.1 depth.2] at play
  obtain ⟨ys,tail,eq⟩ := computed _ _ _ _ play
  have same : ys = xs := List.map_injective_iff.mpr
    (fun _ _ h => Event.challenge.inj h) (List.append_cancel_left (tail.symm.trans events))
  rw [same] at eq
  exact eq

theorem Flow.challenges {roots : Roots} {c d : Cursor} {rest : List Event}
    (xs : List Scalar) (flow : Flow roots c (xs.map Event.challenge ++ rest) d) :
    Delta c (TapeOod.draws xs.length c) (xs.map Event.challenge) ∧
    ReadStore.Move c (TapeOod.draws xs.length c) ∧
    Flow roots (TapeOod.draws xs.length c) rest d := by
  induction xs generalizing c with
  | nil => exact ⟨by simp [Delta,TapeOod.draws],.refl _,flow⟩
  | cons x xs ih =>
    cases flow with
    | cons head tail =>
      have event := head.event
      cases head with
      | sample read =>
        obtain ⟨seen,move,last⟩ := ih tail
        exact ⟨(Delta.one event).then_ seen,(ReadStore.draw_one _ _ _ read).trans move,last⟩


open Aeneas Aeneas.Std Result WP RustPilot ReaderNonce ReaderTranscript

theorem positions (g : Shape) (small : g.mu ≤ 30) {p : Input} {t : T} {es rest : List Event}
    (v : FlatProtocol.Level) (member : v ∈ levels g) (q : Query)
    (pending : Progress p t es) (read : q.Reads v es rest)
    (known : ∃ root, Bound p.roots root v q)
    (depth count : Usize) (hd : depth.val = v.depth) (hc : count.val = v.count) :
    ∃ qs u, RustGeometry.positions NativePositions.adapter t depth count = ok (.Ok qs,u) ∧
      PositionLoop.indices qs = q.indices ∧ Progress p u (q.suffix v rest) := by
  obtain ⟨c,a,flow⟩ := pending
  obtain ⟨⟨result,u⟩,call,qs,eq,post,_⟩ := TapeBufferReader.found
    (NativePositions.supported _ small v member depth count hd hc t c a.state)
  dsimp only at eq
  subst result
  obtain ⟨len,segment⟩ := sequence _ _ challenge_read read.draws
  rw [segment] at flow
  obtain ⟨seen,move,later⟩ := Flow.challenges q.draws flow
  change q.draws.length = NativePositions.draws v at len
  rw [len] at seen move later
  obtain ⟨_,_,_,_,cap⟩ := known
  obtain ⟨_,_,_,_,_,captured,earlier,_⟩ := cap.checked
  exact ⟨qs,u,call,(responds post.depth post.run seen).trans
    (responds post.depth captured earlier).symm,_,a.move post.state post.kept move,later⟩

end Compact.Portable.WhirFlow
