module
import all TapeBufferReader
public import GkrControl.Arithmetic
/-! The only arithmetic parameters of the projected controller are the
    generator of the linear table and its final weighted evaluation. -/
@[expose] public section
namespace RustGkrControl
open Aeneas Aeneas.Std Result WP alloc.vec FlatProtocol
open FlatProtocol.Algebra (Tables Point Round atIndex mul)
open Compact.Portable
open RustReduction (value)
open RustGkrTape (Data)
set_option maxHeartbeats 1200000

def liftRow (p s : Point) : _root_.Array Scalar :=
  ((List.range 256).flatMap fun i => s.map (mul (atIndex p i))).toArray

/-- The check works on the exact table returned by the wiring operation.
    No cursor, verdict or transcript hypothesis occurs in this contract. -/
def Linear [cb : Callbacks] (r : ops.Reduction) (tables : Tables) (rho : Scalar) : Prop :=
  ∀ (g m : Slice ops.F192) (b : ops.F192), g.val.length = 14 → m.val.length = 4 →
    cb.wiring r g m b false ⦃ w =>
      let f := tables.gates rho (g.val.map value) (m.val.map value) (value b)
      value w.2 = f #[] 1 ∧
      ∀ (p s : Slice ops.F192), p.val.length = 8 → s.val.length = 64 →
        cb.check w.1.deref p s ⦃ n =>
          value n = f (liftRow (p.val.map value) (s.val.map value)) 0 ⦄ ⦄

variable [cb : Callbacks] {r : ops.Reduction} {tables : Tables} {rho : Scalar}

theorem Linear.apply (h : Linear r tables rho) (q : Data)
    (g m : Vec ops.F192) (b : ops.F192)
    (hg : g.val.map value = q.gates.map Round.t)
    (hm : m.val.map value = q.memory) (hb : value b = q.beta) :
    ∃ l k, ops.wiring r g.deref m.deref b false = ok (l,k) ∧
      value k = q.linear tables rho #[] 1 ∧
      ∀ (p s : Vec ops.F192), p.val.map value = q.point → s.val.map value = q.slices →
        ∃ n, ops.check_linear l.deref p.deref s.deref = ok n ∧
          value n = q.linear tables rho q.row 0 := by
  have gates : g.val.length = 14 := by
    simpa only [List.length_map,q.gate_count] using congrArg List.length hg
  have mem : m.val.length = 4 := by
    simpa only [List.length_map,q.memory_count] using congrArg List.length hm
  have setup := h g.deref m.deref b
  simp only [Vec.deref,Slice.from_val] at setup
  obtain ⟨⟨l,k⟩,run,bias,check⟩ := TapeBufferReader.found (setup gates mem)
  change value k = tables.gates rho (g.val.map value) (m.val.map value) (value b) #[] 1 at bias
  rw [hg,hm,hb] at bias
  refine ⟨l,k,run,bias,?_⟩
  intro p s hp hs
  have wp : p.val.length = 8 := by
    simpa only [Data.point,List.length_map,q.word_count] using congrArg List.length hp
  have lanes : s.val.length = 64 := by
    simpa only [List.length_map,q.slice_count] using congrArg List.length hs
  have compare := check p.deref s.deref
  simp only [Vec.deref,Slice.from_val] at compare
  obtain ⟨n,run,eq⟩ := TapeBufferReader.found (compare wp lanes)
  change value n = tables.gates rho (g.val.map value) (m.val.map value) (value b)
    (liftRow (p.val.map value) (s.val.map value)) 0 at eq
  rw [hg,hm,hb,hp,hs] at eq
  exact ⟨n,run,eq⟩

end RustGkrControl
