module
public import NativeDecode

/-! Every admitted input also passes the native vote and bitmap precheck.
In particular the word containing the first out-of-range bit, all following
words, and the exact 1,024-seat boundary are handled separately. -/
@[expose] public section
namespace Compact.Portable.NativeInstance
open Aeneas Aeneas.Std Result WP RustPilot RustInstance FlatSpec
set_option maxHeartbeats 1500000

theorem top_clear (i : Input) (st : statement.Statement)
    (h : ReaderDecode.Matches (flatten st) i.s)
    (w : Nat) (hw : w < st.context.bitmap.val.length) (k : Nat)
    (hk : st.context.seats.val ≤ 32*w + k) :
    st.context.bitmap.val[w].val < 2^k := by
  by_contra! ge
  obtain ⟨j, hj, bit⟩ := Nat.exists_ge_and_testBit_of_ge_two_pow ge
  have bound : st.context.bitmap.val[w].val < 2^32 := st.context.bitmap.val[w].hBounds
  have hj32 : j < 32 := by
    by_contra! high
    have clear := Nat.testBit_lt_two_pow (lt_of_lt_of_le bound (Nat.pow_le_pow_right (by decide) high))
    rw [bit] at clear
    contradiction
  have words : st.context.bitmap.val.length = 32 := st.context.bitmap.property
  have lt : 32*w+j < 1024 := by omega
  have sel := ReaderDecode.bitmap_selected (flatten st) i.s h (32*w+j) lt
  simp only [show (32*w+j)/32 = w by omega,show (32*w+j)%32 = j by omega] at sel
  have mem := i.admissible.highBits _ lt (sel.symm.trans bit)
  have seats : st.context.seats.val = i.s.seats.val := h.seats
  omega

private abbrev nonzero :=
  statement.Context.check.closure.Insts.CoreOpsFunctionFnMutTupleShared0U32Bool

private theorem none_set (s : Slice U32) (n : Nat) (ws : List U32) (clear : ∀ w ∈ ws, w = 0#u32) :
    iterAny nonzero s n () ws = ok (false,⟨s,n+ws.length⟩) := by
  induction ws generalizing n with
  | nil => rfl
  | cons w ws ih =>
    rw [iterAny]
    have hz : w = 0#u32 := clear w List.mem_cons_self
    simp only [hz,nonzero,
      statement.Context.check.closure.Insts.CoreOpsFunctionFnMutTupleShared0U32Bool,
      statement.Context.check.closure.Insts.CoreOpsFunctionFnMutTupleShared0U32Bool.call_mut,
      bne_self_eq_false,bind_ok,List.length_cons]
    rw [show n + (ws.length + 1) = n+1+ws.length by omega]
    exact ih (n+1) (fun x hx => clear x (List.mem_cons_of_mem _ hx))

private theorem precommit (i : Input) (st : statement.Statement)
    (h : ReaderDecode.Matches (flatten st) i.s) :
    st.context.vote.round &&& 2147483648#u32 ≠ 0#u32 ∧ st.context.vote.height ≠ 0#u64 := by
  obtain ⟨height, vote⟩ := i.admissible.vote
  constructor
  · intro hzero
    have eq := congrArg UScalar.val hzero
    rw [UScalar.val_and] at eq
    have round : st.context.vote.round.val = i.s.vote.round.val := h.round
    rw [round] at eq
    have bit := congrArg (fun x : Nat => x.testBit 31) eq
    simp only [Nat.testBit_and,vote,Bool.true_and] at bit
    contradiction
  · intro e
    apply height
    rw [← h.height]
    change st.context.vote.height.val = _
    rw [e]
    rfl

theorem context (i : Input) (st : statement.Statement)
    (h : ReaderDecode.Matches (flatten st) i.s) :
    statement.Context.check st.context ⦃ out => out = .Ok () ⦄ := by
  have seats : st.context.seats.val = i.s.seats.val := h.seats
  have legal : 1 ≤ st.context.seats.val ∧ st.context.seats.val ≤ 1024 := by
    rw [seats]
    exact i.admissible.size
  obtain ⟨hv,hh⟩ := precommit i st h
  have mask : statement.PRECOMMIT = ok 2147483648#u32 := by
    unfold statement.PRECOMMIT
    rfl
  unfold statement.Context.check
  step as ⟨q,hq⟩
  simp only [lift,core.ops.range.RangeInclusive.new,RustInstance.core.ops.range.RangeInclusive.contains,
    statement.MAX,bind_ok,mask,hv,hh,ite_false]
  split
  · split
    · step as ⟨word,hw⟩
      step as ⟨shift,hs⟩
      step as ⟨top,ht⟩
      have top_zero : top = 0#u32 := by
        apply UScalar.eq_of_val_eq
        rw [ht,hw,Nat.shiftRight_eq_div_pow]
        apply Nat.div_eq_of_lt
        apply top_clear i st h
        rw [core.convert.num.FromUsizeU16.from_val_eq,hq,hs]
        omega
      simp only [top_zero,bne_self_eq_false,Bool.false_eq_true,ite_false]
      step as ⟨next,hn⟩
      step as ⟨s,sv,_⟩
      have clear : ∀ w ∈ s.val, w = 0#u32 := by
        intro w inSuffix
        rw [sv, Array.to_slice, Slice.from_val] at inSuffix
        obtain ⟨k, hidx, eq⟩ := List.getElem_of_mem inSuffix
        rw [List.getElem_drop] at eq
        rw [← eq]
        apply UScalar.eq_of_val_eq
        have cutoff := top_clear i st h (next.val+k) (by simp at hidx ⊢; omega) 0 (by
          rw [hn,core.convert.num.FromUsizeU16.from_val_eq,hq]
          omega)
        simp only [pow_zero] at cutoff
        change _ = 0
        omega
      simp only [core.slice.Slice.iter,bind_ok,
        RustInstance.core.slice.iter.Iter.Insts.CoreIterTraitsIteratorIteratorSharedAT.any,List.drop_zero]
      rw [none_set s 0 s.val clear, bind_ok]
      exact (spec_ok ..).mpr rfl
    · simp [spec_ok]
  · simp_all
end Compact.Portable.NativeInstance
