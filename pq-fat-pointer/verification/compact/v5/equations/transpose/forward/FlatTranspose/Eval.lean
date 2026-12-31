module
public import FlatTranspose.Compiler
@[expose] public section
namespace FlatTranspose
open ScalarBridge FlatProtocol
set_option maxHeartbeats 1000000 in
theorem eval_exact (arr : Array Nat) (active : Nat) :
    Algebra.circuit arr active = eval arr active := by
  have unitRange (n : Nat) : List.range' [:n].start [:n].size [:n].step = List.range n := by
    rw [List.range_eq_range']; simp [Std.Legacy.Range.size]
  simp only [Algebra.circuit, Array.forIn_pure_yield_eq_foldl, Std.Legacy.Range.forIn_eq_forIn_range',
    List.forIn_pure_yield_eq_foldl, Id.run_pure, pure_bind, eval, round, lane, rotPair, raw,
    seedState, iv, permutation, emitWord, Prod.mk.eta, unitRange]
  rfl

end FlatTranspose
