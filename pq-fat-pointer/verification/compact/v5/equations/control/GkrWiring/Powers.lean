module
public import GkrWiring.Bounds
/-! Recover the powers in the actual accepted Reduction from its prefix proof.
    The native zip uses the first 11,008 of the 16,384 checked gate entries. -/
@[expose] public section
namespace RustGkrControl.Physical
open Aeneas Aeneas.Std ScalarBridge FlatProtocol
open FlatTranspose
open RustReduction (value successive)
open RustWide (toE)
noncomputable section
set_option maxHeartbeats 1400000

theorem successive_eq (rho x : E) (n : Nat) :
    successive (scalar rho) n (scalar x) =
      (List.range n).map (fun i => scalar (x * rho^i)) := by
  induction n generalizing x with
  | zero => rfl
  | succ n ih =>
    rw [successive,← s_mul,ih,List.range_succ_eq_map]
    simp only [List.map_cons,List.map_map,Function.comp_def,pow_zero,mul_one,pow_succ',
      mul_assoc]

def Powers (r : RustReduction.Reduction) (rho : ops.F192) : Prop :=
  r.weights.val.map value = successive (value rho) 11008 1

theorem Powers.list {r : RustReduction.Reduction} {rho : ops.F192} (h : Powers r rho) :
    r.weights.val.map toE = (List.range 11008).map (fun i => (toE rho)^i) := by
  have powers := successive_eq (toE rho) 1 11008
  rw [s_one] at powers
  have map := congrArg (List.map ofScalar) (h.trans powers)
  simpa only [value,List.map_map,Function.comp_def,ofScalar_scalar,one_mul] using map

def triple (beta e power : E) : Triple :=
  let x := e * power
  ⟨x,e * beta,x * (beta * beta)⟩

def gateWeights (entries powers : List E) (beta : E) : Weights :=
  fun i => (List.zipWith (triple beta) entries powers)[i]?.getD ⟨0,0,0⟩

theorem gate_eq (g : List E) (hg : g.length = 14) (rho beta : E) (i : Nat) (hi : i < 11008) :
    gateWeights (weights g) ((List.range 11008).map (fun j => rho^j)) beta i =
      gkrWeight (basis g) rho beta i := by
  have fits : i < 2^g.length := by rw [hg]; omega
  have bound : i < (weights g).length := by rw [weights_length]; exact fits
  have index : i < (List.zipWith (triple beta) (weights g)
      ((List.range 11008).map (fun j => rho^j))).length := by
    rw [List.length_zipWith,List.length_map,List.length_range]
    exact lt_min bound hi
  unfold gateWeights
  rw [List.getElem?_eq_getElem index,Option.getD_some,List.getElem_zipWith,
    List.getElem_map,List.getElem_range,weights_get]
  rfl

theorem layer_eq (g : List E) (hg : g.length = 14) (beta : E)
    {r : RustReduction.Reduction} {rho : ops.F192} (h : Powers r rho) :
    transpose tape state (gateWeights (weights g) (r.weights.val.map toE) beta) =
      transpose tape state (gkrWeight (basis g) (toE rho) beta) := by
  rw [h.list]
  exact transpose_eq _ _ (gate_eq g hg (toE rho) beta)

end
end RustGkrControl.Physical
