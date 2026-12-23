module
public import GkrWiring.Terminal

/-! A concrete interpretation of the two GKR callbacks. The table calls
    are the translated checked_eq source. The transpose, memory pass
    and chunked dot product use their finite semantic models. -/
@[expose] public section
namespace RustGkrControl.Physical
open Aeneas Aeneas.Std alloc.vec Result WP ScalarBridge FlatProtocol
open FlatTranspose
open RustWide (toE ofE)
open RustReduction (value)
noncomputable section
set_option maxHeartbeats 1800000
set_option maxRecDepth 2400

def emit (r : RustReduction.Reduction) (g m : List E) (beta : E) : Vec ops.F192 × ops.F192 :=
  let adj := transpose tape state (gateWeights g (r.weights.val.map toE) beta)
  (stored adj m beta,ofE (constant adj))

def table (r : RustReduction.Reduction) (g m : Slice ops.F192) (b : ops.F192) (xof : Bool) :
    Result (Vec ops.F192 × ops.F192) := do
  if xof then fail .panic
  else
    let gates ← RustEqChecked.eq_table_checked g
    let mem ← RustEqChecked.eq_table_checked m
    ok (emit r (gates.val.map toE) (mem.val.map toE) (toE b))

def check (l p s : Slice ops.F192) : Result ops.F192 := do
  let point ← RustEqChecked.eq_table_checked p
  ok (ofE (terminal (l.val.map toE) (point.val.map toE) (s.val.map toE)))

@[instance_reducible] def callbacks : Callbacks := ⟨table,check⟩

theorem tables (r : RustReduction.Reduction) (g m : Slice ops.F192) (b : ops.F192)
    (hg : g.val.length = 14) (hm : m.val.length = 4) :
    table r g m b false ⦃ out =>
      out = emit r (weights (g.val.map toE)) (weights (m.val.map toE)) (toE b) ⦄ := by
  simp only [table,Bool.false_eq_true,ite_false]
  apply spec_bind (RustEqChecked.checked g (by cases System.Platform.numBits_eq <;> omega))
  intro gates hgates
  apply spec_bind (RustEqChecked.checked m (by cases System.Platform.numBits_eq <;> omega))
  intro mem hmem
  rw [spec_ok,hgates,hmem]

theorem check_eq (l p s : Slice ops.F192) (hp : p.val.length = 8) :
    check l p s ⦃ out =>
      out = ofE (terminal (l.val.map toE) (weights (p.val.map toE)) (s.val.map toE)) ⦄ := by
  unfold check
  apply spec_bind (RustEqChecked.checked p (by cases System.Platform.numBits_eq <;> omega))
  intro point h
  rw [spec_ok,h]

theorem scalar_map (xs : List ops.F192) :
    (xs.map toE).map scalar = xs.map value := by
  rw [List.map_map]
  rfl

theorem value_ofE (x : E) : value (ofE x) = scalar x := by
  rw [value,RustGkrLayer.canonical]

theorem linear {r : RustReduction.Reduction} {rho : ops.F192} (h : Powers r rho) :
    @Linear callbacks r Algebra.tables (value rho) := by
  intro g m b hg hm
  apply spec_mono (tables r g m b hg hm)
  rintro out rfl
  have gates : (g.val.map toE).length = 14 := by rw [List.length_map,hg]
  have memory : (m.val.map toE).length = 4 := by rw [List.length_map,hm]
  simp only [emit,layer_eq _ gates _ h]
  constructor
  · have bias := exact_bias (toE rho) (toE b) (g.val.map toE) (m.val.map toE) gates
    rw [scalar_map,scalar_map] at bias
    rw [value_ofE]
    exact bias.symm
  · intro p s hp hs
    apply spec_mono (check_eq _ p s hp)
    rintro out rfl
    have exactCheck := evaluation (g.val.map toE) (m.val.map toE) (p.val.map toE) (s.val.map toE)
      gates memory (by rw [List.length_map,hp]) (by rw [List.length_map,hs])
      (toE rho) (toE b)
    simp only [scalar_map] at exactCheck
    rw [value_ofE,stored_data]
    exact exactCheck

end
end RustGkrControl.Physical
