module
public import IntroRoute
public import GkrControl.Controller
/-! The independent compression proof includes every operation from the
    earlier sumcheck and ends at the same packing suffix on success. -/
@[expose] public section
namespace RustGkrControl
open Aeneas Aeneas.Std Result WP FlatSpec FlatProtocol
open Compact.Portable Compact.Portable.NativeInitial
open FlatProtocol.Algebra (Tables compression)
open RustGkrTape (Data weight)
open RustReduction (value)
open ScalarBridge (scalar)
noncomputable section
set_option maxHeartbeats 1500000

variable {raw : Bytes} {b last c d : Cursor} {t : ops.Transcript}
    {tables : Tables} {active : Nat} {rho : ops.F192} {g : Shape}
    {xs : List ops.F192} {all pre rest tail : List Event} {q : Data}
    {r : RustReduction.Reduction} {reply : Reply}

def Exit (tables : Tables) (g : Shape) (active : Nat) (raw : Bytes) (last : Cursor)
    (all tail : List Event) (reply : Reply) (u : ops.Transcript) : Prop :=
  match reply with
  | .Err e => e = RustNonce.TranscriptVerifierError.Blake3 ∧
      ∀ es, (compression tables g active).run (all ++ es) = none
  | .Ok opening =>
      Pending raw last u tail ∧
      ∀ es, (compression tables g active).run (all ++ es) =
        some ((opening.point.val.map scalar,opening.slices.val.map scalar),tail ++ es)

theorem exit (cut : RustGkrTape.Cut g c last d rest q tail)
    (accepted : RustStackTape.Exit g raw last all rho xs rest (.Ok r) t)
    {u : ops.Transcript}
    (answer : Answer raw d r q tables active (value rho) reply u) :
    Exit tables g active raw last all tail reply u := by
  have eq := accepted.2.2.2.2 tables active
  have complete (es : List Event) :
      (compression tables g active).run (all ++ es) =
      if q.gate (value r.claim) then
        if q.terminal tables active (value rho) (r.point.val.map value) then
          some ((q.point ++ r.point.val.map value,q.slices),tail ++ es)
        else none
      else none := by
    rw [eq,cut.split,List.append_assoc,Data.after_calls]
  unfold Answer at answer
  split at answer
  · rename_i gate
    obtain ⟨live,post⟩ := answer
    split at post
    · rename_i terminal
      obtain ⟨o,rfl,fields⟩ := post
      refine ⟨⟨d,live,cut.next⟩,?_⟩
      intro es
      rw [complete,ite_eq_left gate,ite_eq_left terminal,fields.point,fields.slices]
    · rename_i terminal
      rw [post]
      exact ⟨rfl,fun es => by rw [complete,ite_eq_left gate,ite_eq_right terminal]⟩
  · rename_i gate
    rw [answer.1]
    exact ⟨rfl,fun es => by rw [complete,ite_eq_right gate]⟩

theorem run [Callbacks] (a : ops.F192)
    (h : RustStackTape.Cut g b last c all pre rest)
    (live : Live raw t c)
    (accepted : RustStackTape.Exit g raw last all rho xs rest (.Ok r) t)
    (room : g.logCalls + 8 ≤ Usize.max)
    (weightEq : value a = weight active (r.point.val.map value))
    (law : Linear r tables (value rho)) :
    verify_scaled t r a ⦃ out =>
      ∃ q d tail, RustGkrTape.Cut g c last d rest q tail ∧
        Answer raw d r q tables active (value rho) out.1 out.2 ∧
        Exit tables g active raw last all tail out.1 out.2 ⦄ := by
  obtain ⟨q,d,tail,cut,pending⟩ := RustGkrTape.prepared h live
  have bound : r.point.val.length + 8 ≤ Usize.max := by rw [accepted.2.1]; exact room
  apply spec_mono (checked r q a pending (fun _ => ⟨weightEq,law,bound⟩))
  intro out answer
  exact ⟨q,d,tail,cut,answer,exit cut accepted answer⟩

theorem capacity (k : Nat) (lower : 1 ≤ k) (upper : k ≤ 1024) :
    (shape k).logCalls + 8 ≤ Usize.max := by
  have bound := (IntroRoute.shape_fits k lower upper).1
  omega
end
end RustGkrControl
