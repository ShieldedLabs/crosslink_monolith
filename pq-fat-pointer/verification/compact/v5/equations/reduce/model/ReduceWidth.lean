module
import all Init.Control.State
import all Init.Control.Option
public import ReduceTail
public import Stack.Compression

/-! A successful compression run, on arbitrary events, establishes the input
    width needed by the coefficient reader. Do not assume that a successful
    Rust length check has already established this fact. -/
@[expose] public section
namespace Compact.Portable.NativeExit.Layout
open FlatSpec FlatProtocol FlatProtocol.Algebra RustStackIntro
set_option maxHeartbeats 1700000
set_option maxRecDepth 2200

private theorem call_count (selector : Point) {claim final : Scalar} {calls out : Point}
    {es rest : List Event} (read : (specification selector claim calls).run es =
      some ((final,out),rest)) : out.length = selector.length + calls.length := by
  induction selector generalizing claim calls es with
  | nil =>
    change some ((claim,calls),es) = some ((final,out),rest) at read
    obtain ⟨⟨_,rfl⟩,_⟩ := Prod.mk.inj (Option.some.inj read) |>.imp_left Prod.mk.inj
    simp
  | cons r rs ih =>
    have head : specification (r::rs) claim calls = (do
        let a ← value
        let b ← value
        let c ← value
        guard (claim == (a ^^^ mul r (b ^^^ c)))
        let t ← sample
        specification rs (poly [a,b,c] t) (t::calls)) := by
      simp only [specification,List.forIn_cons,bind_assoc,pure_bind]
    rw [head] at read
    obtain ⟨_,_,_,read⟩ := WhirFlow.unbind read
    obtain ⟨_,_,_,read⟩ := WhirFlow.unbind read
    obtain ⟨_,_,_,read⟩ := WhirFlow.unbind read
    obtain ⟨_,_,_,read⟩ := WhirFlow.unbind read
    obtain ⟨_,_,_,read⟩ := WhirFlow.unbind read
    rw [ih read,List.length_cons,List.length_cons]
    omega

theorem compression_length {tables : Tables} {g : Shape} {active : Nat}
    {es rest : List Event} {q slices : Point}
    (read : (compression tables g active).run es = some ((q,slices),rest)) :
    q.length = 8 + g.logCalls ∧ slices.length = 64 := by
  rw [compression_begins] at read
  obtain ⟨_,_,_,read⟩ := WhirFlow.unbind read
  obtain ⟨sel,_,selected,read⟩ := WhirFlow.unbind read
  obtain ⟨⟨_,calls⟩,_,rounds,read⟩ := WhirFlow.unbind read
  have width : calls.length = g.logCalls := by
    rw [call_count sel rounds,(WhirFlow.sequence _ _ WhirFlow.challenge_read selected).1]
    rfl
  change (afterCalls _ _ _ _ _).run _ = _ at read
  unfold afterCalls at read
  obtain ⟨_,_,_,read⟩ := WhirFlow.unbind read
  obtain ⟨_,_,_,read⟩ := WhirFlow.unbind read
  obtain ⟨_,_,_,read⟩ := WhirFlow.unbind read
  obtain ⟨_,_,_,read⟩ := WhirFlow.unbind read
  obtain ⟨_,_,_,read⟩ := WhirFlow.unbind read
  obtain ⟨_,_,_,read⟩ := WhirFlow.unbind read
  obtain ⟨_,_,_,read⟩ := WhirFlow.unbind read
  obtain ⟨_,_,_,read⟩ := WhirFlow.unbind read
  obtain ⟨_,_,words,read⟩ := WhirFlow.unbind read
  obtain ⟨_,_,values,read⟩ := WhirFlow.unbind read
  obtain ⟨_,_,_,read⟩ := WhirFlow.unbind read
  simp only [StateT.run_pure] at read
  obtain ⟨⟨rfl,rfl⟩,_⟩ := read
  refine ⟨?_,(WhirFlow.sequence _ _ WhirFlow.value_read values).1⟩
  rw [List.length_append,List.length_map,List.length_reverse,(WhirFlow.layers words).1,width]

end Compact.Portable.NativeExit.Layout
