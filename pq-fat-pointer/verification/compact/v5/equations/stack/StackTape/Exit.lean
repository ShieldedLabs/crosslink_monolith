module
import all Init.Control.State
import all Init.Control.Option
public import StackTape.Agreement

/-! Factor the accepted prefix out of the independent mathematical
    compression verifier. Preserve the residual event list verbatim. -/
@[expose] public section
namespace RustStackTape
open Aeneas Aeneas.Std Result WP FlatSpec FlatProtocol
open Compact.Portable Compact.Portable.NativeInitial
open RustStackIntro (Message refEvent checked specification afterCalls)
open RustReduction (value successive)
open FlatProtocol.Algebra (Point Tables compression)
set_option maxHeartbeats 1850000
set_option maxRecDepth 2400

theorem checked_length (xs : List ops.F192) (ms : List Message) (claim : Scalar)
    {chosen : List ops.F192} {out : Scalar}
    (ok : (checked xs ms claim).1 = some (chosen,out)) :
    chosen.length = ms.length := by
  induction ms generalizing claim xs chosen out with
  | nil =>
    cases xs with
    | nil =>
      simp only [checked,Option.some.injEq,Prod.mk.injEq] at ok
      rw [←ok.1]
      rfl
    | cons => contradiction
  | cons m ms ih =>
    cases xs with
    | nil => contradiction
    | cons r rs =>
      rw [checked] at ok
      split at ok
      · generalize same : checked rs ms m.eval = answer at ok
        obtain ⟨(_|pair),tail⟩ := answer
        · contradiction
        obtain ⟨point,v⟩ := pair
        obtain ⟨rfl,rfl⟩ := Prod.mk.inj (Option.some.inj ok)
        have size := ih rs m.eval (chosen := point) (out := v) (by rw [same])
        simp [size]
      · contradiction

variable {g : Shape} {raw : Bytes} {b last middle : Cursor} {rest tail : List Event}
    {t : ReaderNonce.T} {rho : ops.F192} {xs : List ops.F192} {ms : List Message}

theorem Answer.length {r : ops.Reduction}
    (answer : Answer raw middle rho xs ms (.Ok r) t)
    (size : xs.length = ms.length) : r.point.val.length = ms.length := by
  have ref := (answer.reference []).1
  rw [RustStackIntro.ref_rounds ms xs 0 [] [] size] at ref
  cases h : (checked xs ms 0).1 with
  | none => simp [h] at ref
  | some pair =>
    obtain ⟨point,final⟩ := pair
    simp only [h,Option.map_some,Option.some.injEq,Prod.mk.injEq,List.append_nil] at ref
    have length := congrArg List.length ref.1.2
    simp only [List.length_reverse,List.length_map] at length
    exact length.symm.trans (checked_length xs ms 0 h)

def Exit (g : Shape) (raw : Bytes) (last : Cursor) (rest : List Event) (rho : ops.F192)
    (xs : List ops.F192) (tail : List Event) (v : TapeResult) (u : ReaderNonce.T) : Prop :=
  match v with
  | .Err _ => ∀ tables active es, (compression tables g active).run (rest ++ es) = none
  | .Ok r =>
    Pending raw last u tail ∧ r.point.val.length = g.logCalls ∧ r.selector.val = xs ∧
    r.weights.val.map value = successive (value rho) 11008 1 ∧
    ∀ tables active es,
      (compression tables g active).run (rest ++ es) =
      (afterCalls tables active (value rho) (value r.claim)
        (r.point.val.map value)).run (tail ++ es)

theorem cut_prefix (h : Cut g b last middle rest (trace rho xs ms) tail)
    (len : xs.length = g.logCalls) (tables : Tables) (active : Nat) (es : List Event) :
    (compression tables g active).run (rest ++ es) =
      Option.bind ((specification (xs.map value) 0 []).run (ms.flatMap refEvent ++ (tail ++ es)))
        (fun r => (afterCalls tables active (value rho) r.1.1 r.1.2.reverse).run r.2) := by
  have first (end_ : List Event) :
      Algebra.sample.run (.challenge (value rho) :: end_) = some (value rho,end_) := rfl
  have second := draw_events (xs.map value) (ms.flatMap refEvent ++ (tail ++ es))
  rw [List.length_map,len] at second
  rw [RustStackIntro.compression_begins,h.split,trace,choices]
  simp only [List.cons_append,List.append_assoc,StateT.run_bind,first,
    Option.bind_eq_bind,Option.bind,second]

theorem exit {v : TapeResult}
    (h : Cut g b last middle rest (trace rho xs ms) tail)
    (len : xs.length = g.logCalls) (count : ms.length = g.logCalls)
    (answer : Answer raw middle rho xs ms v t) :
    Exit g raw last rest rho xs tail v t := by
  cases v with
  | Err e =>
    intro tables active es
    rw [cut_prefix h len,answer.reference (tail ++ es)]
    rfl
  | Ok r =>
    have live : Live raw t middle := answer.exact
    have ref := answer.reference []
    refine ⟨⟨middle,live,h.next⟩,(answer.length (len.trans count.symm)).trans count,
      ref.2.1,ref.2.2,?_⟩
    intro tables active es
    rw [cut_prefix h len,(answer.reference (tail ++ es)).1]
    simp only [Option.bind,List.reverse_reverse]

end RustStackTape
