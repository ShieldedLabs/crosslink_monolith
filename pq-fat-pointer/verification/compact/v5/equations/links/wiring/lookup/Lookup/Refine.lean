module
public import Lookup.Base
@[expose] public section
namespace RustEval.Lookup
open FlatProtocol FlatProtocol.Algebra FlatSpec ScalarBridge FatPointer Wiring
open scoped FlatTranspose
noncomputable section
set_option maxHeartbeats 100000
set_option maxRecDepth 2000

set_option linter.auxLemma false in
theorem match_rule.{u} : @rule.match_1.{u} = @linkMap.match_1.{u} := rfl

/-- Factor the protocol implementation itself into the two loop bodies. -/
theorem fold_exact (s : Statement) (r : Roster s) (hints : Bytes) (selector col p : Point) :
    foldPlans (eqTable selector) col (eqTable p) (selected s r hints) =
      linkMap s r hints selector col p := by
  unfold foldPlans selected
  rw [List.forIn_map]
  unfold chunk rule linkMap
  rw [match_rule]


end
end RustEval.Lookup
