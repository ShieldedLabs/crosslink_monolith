module
public import RustInstance.Funs
public import NamedPathInput

@[expose] public section
namespace NamedRoster.Instance
open Aeneas Aeneas.Std Result WP RustPilot RustInstance

abbrev decode := v5.Solver.Insts.Rust_instanceV5BindingReplayStatementInstance.decode
abbrev construct := v5.Solver.Insts.Rust_instanceV5BindingReplayStatementInstance.instance

def flatten (st : statement.Statement) : RustDecode.Fields :=
  let v := st.context.vote
  ⟨v.«namespace», v.tfc_hash, v.height, v.round, st.context.seats, st.context.bitmap, st.roster⟩

theorem decode_fields (raw : Slice U8) :
    (do let val ← decode raw; ok (val.map flatten)) = RustDecode.statement raw := by
  unfold decode v5.Solver.Insts.Rust_instanceV5BindingReplayStatementInstance.decode
    v5.decode_statement v5.decode.statement
  obtain ⟨out, result, _⟩ := Driver.returns (Decode.statement raw)
  rw [result, bind_ok]
  cases out <;> simp only [Option.map_none, Option.map_some, bind_ok,
    RustInstance.core.option.Option.Insts.CoreOpsTry_traitTry.branch,
    RustInstance.core.option.Option.Insts.CoreOpsTry_traitFromResidualOptionNever.from_residual,
    flatten, decodeFields]

theorem decoded (raw : Slice U8) :
    decode raw ⦃ out => match out with
      | none => (bytes raw).length ≠ 238
      | some st => (bytes raw).length = 238 ∧ Decode.Matches (bytes raw) (flatten st) ⦄ := by
  have checked := Decode.statement raw
  rw [← decode_fields] at checked
  cases computed : decode raw using Result.cases with
  | ret st =>
    rw [computed, bind_ok, spec_ok] at checked
    cases st <;> simpa [spec_ok] using checked
  | vis => simp [computed] at checked
  | div => simp [computed] at checked

theorem dimensions : v5._ = ok () := by
  unfold v5._ v5.paths.ROW v5.paths.HINT RustPaths.ROW RustPaths.HINT compact.ROW HINT
  simp [massert]

private theorem top_clear {raw payload : Bytes} {used : Nat} (st : statement.Statement)
    (parsed : Decode.Matches raw (flatten st)) (valid : Pilot.Admits raw payload used)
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
  have sel := Decode.bitmap_selected raw (flatten st) valid.1 parsed (32*w+j) lt
  simp only [flatten, Compact.Portable.PathCount.bit, dite_eq_left lt,
    show (32*w+j)/32 = w by omega, show (32*w+j)%32 = j by omega] at sel
  have marked : Pilot.selected raw (32*w+j) := by
    apply of_decide_eq_true
    rw [← sel, bit]
  have seats : st.context.seats.val = Pilot.u16 raw 76 := parsed.seats.trans (PathInput.seats raw valid.1)
  exact valid.2.2.2.2.2.2.1 _ (by omega) lt marked

private theorem field_bit (raw : Bytes) (start width j : Nat)
    (fits : start + width ≤ raw.length) (bit : j < 8 * width) :
    (Compact.Portable.PathWords.low width (Decode.field raw start width)).testBit j =
      (Pilot.byte raw (start + j/8)).testBit (j%8) := by
  have size : (Decode.field raw start width).length = width := by
    simp only [Decode.field, List.length_take, List.length_drop]
    omega
  rw [Decode.low_bit _ _ _ (by omega) bit]
  simp [Decode.field, Pilot.byte, List.getElem?_drop, show j/8 < width by omega]

private theorem precommit {raw payload : Bytes} {used : Nat} (st : statement.Statement)
    (parsed : Decode.Matches raw (flatten st)) (valid : Pilot.Admits raw payload used) :
    st.context.vote.round &&& 2147483648#u32 ≠ 0#u32 ∧ st.context.vote.height ≠ 0#u64 := by
  have length := valid.1
  have round : st.context.vote.round.val = _ := parsed.round
  have height : st.context.vote.height.val = _ := parsed.height
  constructor
  · intro hzero
    have eq := congrArg UScalar.val hzero
    rw [UScalar.val_and, round] at eq
    have bit := congrArg (fun x : Nat => x.testBit 31) eq
    simp only [Nat.testBit_and] at bit
    rw [field_bit raw 72 4 31 (by omega) (by decide)] at bit
    have flag : 128 ≤ Pilot.byte raw 75 := valid.2.2.2.1
    have bound := RustPilot.byte_lt raw 75
    have high : (Pilot.byte raw 75).testBit 7 = true := by
      rw [Nat.testBit, Nat.shiftRight_eq_div_pow]
      have one : Pilot.byte raw 75 / 128 = 1 := by omega
      rw [one]
      rfl
    change ((Pilot.byte raw 75).testBit 7 && true) = false at bit
    simp [high] at bit
  · intro hzero
    rw [hzero] at height
    have zero : Compact.Portable.PathWords.low 8 (Decode.field raw 64 8) = 0 := height.symm
    obtain ⟨j, hj, hn⟩ := valid.2.2.1
    apply hn
    apply Nat.eq_of_testBit_eq
    intro k
    have bound := RustPilot.byte_lt raw (64+j)
    by_cases hk : k < 8
    · have eq := congrArg (fun x : Nat => x.testBit (8*j+k)) zero
      rw [field_bit raw 64 8 _ (by omega) (by omega),
        show (8*j+k)/8 = j by omega, show (8*j+k)%8 = k by omega] at eq
      simpa using eq
    · rw [Nat.testBit_lt_two_pow (lt_of_lt_of_le bound
        (Nat.pow_le_pow_right (by decide : 0 < 2) (by omega : 8 ≤ k))), Nat.zero_testBit]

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

theorem context {raw payload : Bytes} {used : Nat} (st : statement.Statement)
    (parsed : Decode.Matches raw (flatten st)) (valid : Pilot.Admits raw payload used) :
    statement.Context.check st.context ⦃ out => out = .Ok () ⦄ := by
  have size := valid.1
  have seats : st.context.seats.val = Pilot.u16 raw 76 := parsed.seats.trans (PathInput.seats raw size)
  have legal : 1 ≤ st.context.seats.val ∧ st.context.seats.val ≤ 1024 := by
    rw [seats]
    exact ⟨valid.2.2.2.2.1, valid.2.2.2.2.2.1⟩
  obtain ⟨hv, hh⟩ := precommit st parsed valid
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
        apply top_clear st parsed valid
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
        have cutoff := top_clear st parsed valid (next.val+k) (by simp at hidx ⊢; omega) 0 (by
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
theorem paths (raw rows hints tail : Slice U8) (st : statement.Statement)
    (parsed : Decode.Matches (bytes raw) (flatten st))
    (admitted : Read.parts (bytes raw) (bytes rows ++ bytes hints ++ bytes tail) =
      some (bytes rows, bytes hints, bytes tail)) :
    v5.paths.read_vec (core.convert.num.FromUsizeU16.from st.context.seats) st.context.bitmap rows hints
      ⦃ out => ∃ v, out = .Ok v ∧
        Compact.Portable.PathVector.view v = Compact.Portable.PathReader.model (bytes rows) (bytes hints)
          (PathInput.markedSeats (bytes raw)) 0 ⦄ := by
  obtain ⟨valid, rowCount, hintCount, _⟩ := Read.parts_layout admitted
  have size := valid.1
  let n := core.convert.num.FromUsizeU16.from st.context.seats
  have n_eq : n.val = Pilot.u16 (bytes raw) 76 :=
    (core.convert.num.FromUsizeU16.from_val_eq _).trans (parsed.seats.trans (PathInput.seats _ size))
  have cap : n.val ≤ 1024 := n_eq ▸ valid.2.2.2.2.2.1
  have marks := Decode.marked_order (bytes raw) (flatten st) size parsed n.val cap
  rw [n_eq] at marks
  change Compact.Portable.PathCount.marked st.context.bitmap 0 (Pilot.u16 (bytes raw) 76) =
    PathInput.markedSeats (bytes raw) at marks
  have expected := PathInput.admitted_layout admitted
  simp only [PathInput.expected, size, ↓reduceIte, PathInput.seats _ size] at expected
  have good : Compact.Portable.PathReader.reject n.val rows.val.length hints.val.length
      (Compact.Portable.PathCount.marked st.context.bitmap 0 n.val).length = none := by
    rw [n_eq, marks, ← bytes_length rows, ← bytes_length hints]
    split at expected
    · assumption
    · cases expected
  unfold v5.paths.read_vec
  apply spec_bind (Compact.Portable.PathVector.read n st.context.bitmap rows hints)
  intro answer result
  rw [good] at result
  obtain ⟨v, rfl, _count, view⟩ := result
  rw [n_eq, marks] at view
  exact (spec_ok _).mpr ⟨v, rfl, view⟩

end NamedRoster.Instance
