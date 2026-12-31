module
public import GkrWiring.Storage
/-! The weighted check indexes 256 consecutive chunks of 64 entries.
    The finite read bounds discharge all defaults in the table lookup. -/
@[expose] public section
namespace RustGkrControl.Physical
open Aeneas Aeneas.Std alloc.vec ScalarBridge FlatProtocol
open FlatTranspose
open RustWide (toE ofE)
open Finset
noncomputable section
set_option maxHeartbeats 1650000

def terminal (l p s : List E) : E :=
  checkValue (readSlice l) (readSlice p) (readSlice s)

theorem terminal_eq (g m p s : List E) (hm : m.length = 4) (hp : p.length = 8)
    (rho beta : E) :
    terminal (entries (transpose tape state (gkrWeight (basis g) rho beta)) (weights m) beta)
      (weights p) s =
    checkValue (wiring (basis g) (basis m) rho beta).1 (basis p) (readSlice s) := by
  unfold terminal checkValue
  apply sum_congr rfl
  intro i hi
  have inside := mem_range.mp hi
  have bound : i < 2^p.length := by rw [hp]; omega
  have read : readSlice (weights p) i = basis p i := basis_exact p i bound
  rw [read]
  apply congrArg (fun z => basis p i * z)
  apply sum_congr rfl
  intro j hj
  have index := mem_range.mp hj
  rw [entries_read _ _ hm _ _ (by omega)]
  rfl

theorem evaluation (g m p s : List E) (hg : g.length = 14) (hm : m.length = 4)
    (hp : p.length = 8) (hs : s.length = 64) (rho beta : E) :
    scalar (terminal (entries (transpose tape state (gkrWeight (basis g) rho beta)) (weights m) beta)
      (weights p) s) =
    Algebra.gateMap (scalar rho) (g.map scalar) (m.map scalar) (scalar beta)
      (liftRow (p.map scalar) (s.map scalar)) 0 := by
  rw [terminal_eq g m p s hm hp rho beta]
  exact (exact_check rho beta g m p s hg hs).symm

end
end RustGkrControl.Physical
