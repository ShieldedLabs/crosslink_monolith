module
public import GkrMachine.Word
/-! Traverse coefficient chunks in increasing order. Each block reduces
    once, then multiplies by that block's checked point weight. -/
@[expose] public section
namespace RustGkrControl.Machine
open Aeneas Aeneas.Std Result ScalarBridge FlatTranspose Finset
noncomputable section
set_option maxHeartbeats 1550000

def visitBlocks (cpu : Backend) (c w s : Nat → E) : Nat → Result E
  | 0 => ok 0
  | n+1 => do
    let acc ← visitBlocks cpu c w s n
    let dot ← block cpu c s n
    let term ← multiply cpu (w n) dot
    accumulate acc term

theorem visit_ok (cpu : Backend) (c w s : Nat → E) (n : Nat) :
    visitBlocks cpu c w s n =
      ok (∑ b ∈ range n, w b * ∑ j ∈ range 64, c (64*b+j) * s j) := by
  induction n with
  | zero => rw [visitBlocks,sum_range_zero]
  | succ n ih =>
    rw [visitBlocks,ih,bind_ok,block_ok,bind_ok,multiply_ok,bind_ok,accumulate_ok,sum_range_succ _ n]

/-- The physical table and coefficient lengths fix the native zip.
    This lemma ensures every list read is within the respective bound. -/
theorem indices (l w s : List E) (hl : l.length = 16384)
    (hw : w.length = 256) (hs : s.length = 64) :
    min (l.length/64) w.length = 256 ∧ l.length % 64 = 0 ∧
    ∀ i < 256, ∀ j < 64, i < w.length ∧ j < s.length ∧ 64*i+j < l.length := by
  rw [hl,hw,hs]
  exact ⟨rfl,rfl,fun i hi j hj => ⟨hi,hj,by omega⟩⟩

def evaluate (cpu : Backend) (l w s : List E) : Result E :=
  visitBlocks cpu (readSlice l) (readSlice w) (readSlice s) (min (l.length/64) w.length)

theorem weighted (cpu : Backend) (l w s : List E) (hl : l.length = 16384)
    (hw : w.length = 256) (hs : s.length = 64) :
    evaluate cpu l w s = ok (Physical.terminal l w s) := by
  rw [evaluate,(indices l w s hl hw hs).1,visit_ok]
  rfl

theorem x86 (l w s : List E) (hl : l.length = 16384) (hw : w.length = 256)
    (hs : s.length = 64) :
    evaluate .x86 l w s = ok (Physical.terminal l w s) := weighted .x86 l w s hl hw hs

theorem apple (l w s : List E) (hl : l.length = 16384) (hw : w.length = 256)
    (hs : s.length = 64) :
    evaluate .apple l w s = ok (Physical.terminal l w s) := weighted .apple l w s hl hw hs

end
end RustGkrControl.Machine
