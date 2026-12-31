module
import all TapeBufferReader
public import GkrMachine.Packed
/-! Reuse the same checked equality-table calls and finite transpose.
    Replace the two-lane weight operation and all 256 weighted dot
    products with the corresponding translated arithmetic for each CPU. -/
@[expose] public section
namespace RustGkrControl.Machine
open Aeneas Aeneas.Std Result WP alloc.vec ScalarBridge FlatProtocol
open Compact.Portable FlatTranspose
open RustWide (toE ofE)
open RustReduction (value)
noncomputable section
set_option maxHeartbeats 1800000
set_option maxRecDepth 2400

def table (cpu : Backend) (r : RustReduction.Reduction) (g m : Slice ops.F192)
    (b : ops.F192) (xof : Bool) : Result (Vec ops.F192 × ops.F192) := do
  if xof then fail .panic
  else
    let beta := toE b
    let square ← multiply cpu beta beta
    let gates ← RustEqChecked.eq_table_checked g
    let ws ← triples cpu beta square (gates.val.map toE) (r.weights.val.map toE)
    let adj := transpose tape state (fun i => ws[i]?.getD ⟨0,0,0⟩)
    let mem ← RustEqChecked.eq_table_checked m
    ok (Physical.stored adj (mem.val.map toE) beta,ofE (constant adj))

def check (cpu : Backend) (l p s : Slice ops.F192) : Result ops.F192 := do
  let point ← RustEqChecked.eq_table_checked p
  let x ← evaluate cpu (l.val.map toE) (point.val.map toE) (s.val.map toE)
  ok (ofE x)

@[instance_reducible] def callbacks (cpu : Backend) : Callbacks := ⟨table cpu,check cpu⟩

theorem tables (cpu : Backend) (r : RustReduction.Reduction) (g m : Slice ops.F192) (b : ops.F192) :
    table cpu r g m b false = Physical.table r g m b false := by
  simp only [table,Physical.table,Bool.false_eq_true,ite_false,multiply_ok,triples_ok,bind_ok]
  rfl

theorem check_eq (cpu : Backend) (l p s : Slice ops.F192)
    (hl : l.val.length = 16384) (hp : p.val.length = 8) (hs : s.val.length = 64) :
    check cpu l p s = Physical.check l p s := by
  obtain ⟨w,h,hw⟩ := TapeBufferReader.found
    (RustEqChecked.checked p (by cases System.Platform.numBits_eq <;> omega))
  have sz : (w.val.map toE).length = 256 := by
    rw [hw,weights_length,List.length_map,hp]
    decide
  rw [check,Physical.check,h,bind_ok,bind_ok]
  rw [weighted cpu _ _ _ (by rw [List.length_map,hl]) sz (by rw [List.length_map,hs]),bind_ok]

theorem linear (cpu : Backend) {r : RustReduction.Reduction} {rho : ops.F192}
    (h : Physical.Powers r rho) :
    @Linear (callbacks cpu) r Algebra.tables (value rho) := by
  intro g m b hg hm
  obtain ⟨out,call,eq⟩ := TapeBufferReader.found (Physical.tables r g m b hg hm)
  have result := Physical.linear h g m b hg hm
  have portable : @Callbacks.wiring Physical.callbacks r g m b false = ok out := call
  have machine : @Callbacks.wiring (callbacks cpu) r g m b false = ok out :=
    (tables cpu r g m b).trans call
  rw [portable,spec_ok] at result
  rw [machine,spec_ok]
  refine ⟨result.1,?_⟩
  intro p s hp hs
  have len : out.1.deref.val.length = 16384 := by
    rw [eq,Vec.deref,Slice.from_val]
    exact Physical.stored_length ..
  have same : @Callbacks.check (callbacks cpu) out.1.deref p s =
      @Callbacks.check Physical.callbacks out.1.deref p s := check_eq cpu _ p s len hp hs
  rw [same]
  exact result.2 p s hp hs

end
end RustGkrControl.Machine
