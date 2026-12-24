module
public import RustMessage
public import NamedConstruct

@[expose] public section
namespace NamedRoster.Message
open Aeneas Aeneas.Std Result WP RustMessage
open Compact.Portable.PathWords (limbs)

inductive Write where
  | key (row : Nat) (words : List Nat)
  | zeroSuffix (row first : Nat)
  | word (row column value : Nat)

structure SinkLaw {W : Type} (sink : Wiring W) (view : W → List Write) : Prop where
  key (t : W) (row : Usize) (words : Array U64 4#usize) :
    sink.fix_key t row words ⦃ out => view out = view t ++ [.key row.val (limbs words)] ⦄
  zeroSuffix (t : W) (row first : Usize) :
    sink.zero_suffix t row first ⦃ out => view out = view t ++ [.zeroSuffix row.val first.val] ⦄
  word (t : W) (row col : Usize) (value : U64) :
    sink.fix t row col value ⦃ out => view out = view t ++ [.word row.val col.val value.val] ⦄

def writes (inputWords : List U64) (row column : Nat) : List Write :=
  (inputWords.zipIdx column).map (fun (v, i) => .word row i v.val)

theorem loop {W : Type} {sink : Wiring W} {view : W → List Write}
    (laws : SinkLaw sink view) (b : Builder W) (inputWords : Slice U64) (row i : Usize)
    (size : inputWords.val.length ≤ 6) (bound : i.val ≤ inputWords.val.length) :
    Builder.message_prefix_loop sink b inputWords row i ⦃ out =>
      out.next = b.next ∧ out.key = b.key ∧
        view out.sink = view b.sink ++ writes (inputWords.val.drop i.val) row.val (4 + i.val) ⦄ := by
  rw [Builder.message_prefix_loop]
  split
  · have index : i.val < inputWords.val.length := by scalar_tac
    step as ⟨col, colEq⟩
    step as ⟨word, wordEq⟩
    apply spec_bind (laws.word b.sink row col word)
    intro next output
    step as ⟨j, nextEq⟩
    apply spec_mono (loop laws { b with sink := next } inputWords row j size (by omega))
    rintro out ⟨sameNext, sameKey, rest⟩
    refine ⟨sameNext, sameKey, ?_⟩
    simp only at rest
    rw [rest, output, List.drop_eq_getElem_cons index]
    simp only [writes, List.zipIdx_cons, List.map_cons, List.append_assoc]
    rw [colEq, wordEq, nextEq, Nat.add_assoc]
    rfl
  · have done : i.val = inputWords.val.length := by scalar_tac
    simp [spec_ok, done, writes]
termination_by inputWords.val.length - i.val
decreasing_by scalar_decr_tac

def header (key : List Nat) (words : Nat) : List Write :=
  [.key 0 key, .zeroSuffix 0 (4 + words), .word 0 12 0, .word 0 13 ((27 <<< 32) + 8 * words)]

private theorem begin_row {W : Type} {sink : Wiring W} {view : W → List Write}
    (laws : SinkLaw sink view) (b : Builder W) (start : b.next = 0#usize) (len : Usize)
    (legal : len = 32#usize ∨ len = 48#usize) :
    Builder.call sink b 0#u64 len ⦃ out =>
      out.1 = 0#usize ∧ out.2.next = 1#usize ∧ out.2.key = b.key ∧
      view out.2.sink = view b.sink ++ header (limbs b.key) (len.val/8) ⦄ := by
  unfold Builder.call
  rw [start]
  step as ⟨next, hnext⟩
  have nextEq : next = 1#usize := UScalar.eq_of_val_eq (by scalar_tac)
  simp only [show (0#usize != 2#usize) = true by decide, ↓reduceIte]
  apply spec_bind (laws.key b.sink 0#usize b.key)
  intro keyed keyEq
  step as ⟨words, wordsEq⟩
  step as ⟨first, firstEq⟩
  apply spec_bind (laws.zeroSuffix keyed 0#usize first)
  intro padded zeroEq
  apply spec_bind (laws.word padded 0#usize 12#usize 0#u64)
  intro counted countEq
  apply spec_bind (UScalar.cast_inBounds_spec _ _ (by rcases legal with rfl | rfl <;> scalar_tac))
  intro len64 lenEq
  step as ⟨flags, flagsEq⟩
  simp only [lift, bind_ok]
  apply spec_bind (laws.word counted 0#usize 13#usize (len64 ||| flags))
  intro out eq
  have info : (len64 ||| flags).val = (27 <<< 32) + 8 * (len.val / 8) := by
    rw [UScalar.val_or, lenEq, flagsEq]
    have sizeEq : U64.size = 2 ^ 64 := by scalar_tac
    rw [sizeEq]
    have width : len.val = 32 ∨ len.val = 48 := by
      rcases legal with rfl | rfl
      · left; scalar_tac
      · right; scalar_tac
    rcases width with w | w <;> rw [w] <;> decide +kernel
  rw [spec_ok]
  refine ⟨rfl, nextEq, rfl, ?_⟩
  rw [eq, countEq, zeroEq, keyEq, info, header, firstEq, wordsEq]
  simp

def project (p : RustPaths.Path) : RustMessage.Path :=
  ⟨p.pk, p.finalizer, p.digest, p.messages⟩

theorem named {W : Type} {sink : Wiring W} {view : W → List Write}
    (laws : SinkLaw sink view) (b : Builder W) (p : RustPaths.Path)
    (finalizer : Array U64 4#usize) (selected : p.finalizer = some finalizer)
    (start : b.next = 0#usize) :
    RustMessage.root sink b (project p) ⦃ out =>
      out.1 = 0#usize ∧ out.2.next = 1#usize ∧ out.2.key = b.key ∧
      view out.2.sink = view b.sink ++
        (header (limbs b.key) 4 ++ writes finalizer.val 0 4) ⦄ := by
  unfold RustMessage.root Builder.message_prefix
  simp only [project, selected]
  have indices : core.array.Array.index (core.ops.index.IndexSlice
      (core.slice.index.SliceIndexRangeFullSlice U64)) finalizer () =
      ok finalizer.to_slice := rfl
  rw [indices, bind_ok]
  let inputWords := finalizer.to_slice
  have size : inputWords.val.length = 4 := by simp [inputWords]
  step as ⟨len, computed⟩
  have lenEq : len = 32#usize := UScalar.eq_of_val_eq (by scalar_tac)
  apply spec_bind (begin_row laws b start len (.inl lenEq))
  rintro ⟨row, next⟩ ⟨rfl, nextEq, keyEq, trace⟩
  apply spec_bind (loop laws next inputWords 0#usize 0#usize (by omega) (by scalar_tac))
  rintro out ⟨done, keyOut, read⟩
  rw [spec_ok]
  refine ⟨rfl, done.trans nextEq, keyOut.trans keyEq, ?_⟩
  rw [read, trace, lenEq]
  simp [List.append_assoc, inputWords]

/-- The word slice selected by the native message prefix belongs to the
    same roster seat that supplied this path. -/
theorem finalizer_of_path {ctx : RustInstance.Instance} {st rows hints : Bytes}
    (formed : Instance.Matches ctx st rows hints) (j : Nat)
    (hasPath : j < ctx.paths.val.length) (hasSeat : j < (PathInput.markedSeats st).length) :
    ∃ f, ctx.paths.val[j].finalizer = some f ∧
      limbs f = Compact.Portable.PathWords.digestWords
        (NamedRoster.finalizer rows (PathInput.markedSeats st)[j]) := by
  have all := congrArg (List.map Compact.Portable.PathReader.Path.finalizer) formed.paths
  rw [PathInput.names] at all
  change (ctx.paths.val.map Compact.Portable.PathVector.project).map _ = _ at all
  have selected := List.getElem_of_eq all
    (i := j) (by simpa using hasPath)
  simp only [List.getElem_map, Compact.Portable.PathVector.project] at selected
  cases found : ctx.paths.val[j].finalizer with
  | none => simp [found] at selected
  | some f =>
    exact ⟨f, rfl, Option.some.inj (by simpa only [found, Option.map_some] using selected)⟩

end NamedRoster.Message
