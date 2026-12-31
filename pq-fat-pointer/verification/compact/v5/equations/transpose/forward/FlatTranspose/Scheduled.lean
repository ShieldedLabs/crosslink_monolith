module
public import FlatTranspose.Compiler
@[expose] public section
namespace FlatTranspose

set_option maxRecDepth 60000 in
set_option maxHeartbeats 1500000 in
theorem schedule_cert : completed.2.ok ∧ completed.2.rest = [] ∧
    completed.2.s.size = 16 ∧ ∀ i : Fin 16, sl completed.2.s i.val = state i.val := by
  decide +kernel

end FlatTranspose
