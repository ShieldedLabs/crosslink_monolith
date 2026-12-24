module
public import NamedEncode

/-! The constructor's four little-endian u64 key words use its actual
array::from_fn closure, with every index and slice conversion in bounds. -/
@[expose] public section
namespace NamedRoster.Instance
open Aeneas Aeneas.Std Result WP RustPilot RustInstance
open Compact.Portable
open Compact.Portable.PathWords (low)
open Compact.Portable.Standard (rootBytes)
set_option maxHeartbeats 1100000

private theorem one_word (p : Slice U8) (len : p.val.length = 32)
    (i : Usize) (hi : i.val < (4#usize).val) :
    words.closure.Insts.CoreOpsFunctionFnMutTupleUsizeU64.call_mut (N := 4#usize) p i
      ⦃ out => out.1.val = low 8 ((bytes p).drop (8*i.val)) ∧ out.2 = p ⦄ := by
  unfold words.closure.Insts.CoreOpsFunctionFnMutTupleUsizeU64.call_mut
  step as ⟨start, hs⟩
  step as ⟨stop, he⟩
  step as ⟨part, hp, hl⟩
  step as ⟨r, hr⟩
  cases r with
  | Err x =>
    cases x
    simp only at hr
    exfalso
    apply hr
    scalar_tac
  | Ok arr =>
    simp only at hr
    simp only [core.result.Result.unwrap,bind_ok,lift,spec_ok]
    rw [Decode.le64]
    simp only [bytes,Array.to_slice,Slice.from_val,hr.1,hp,List.slice,he,Nat.add_sub_cancel_left,
      hs,List.map_take,List.map_drop,and_true]
    have id_take (raw : Bytes) : (raw.take 8).take 8 = raw.take 8 := by
      rw [List.take_take]
      rfl
    unfold low
    let parse (raw : Bytes) := (BitVec.fromLEBytes (raw.map UInt8.toBitVec)).toNat
    change parse (((bytes p).drop (8 * i.val)).take 8 |>.take 8) = parse (((bytes p).drop (8 * i.val)).take 8)
    rw [id_take]

theorem words_key (p : Slice U8) (len : p.val.length = 32) :
    words 4#usize p ⦃ key => PathWords.limbs key = PathWords.digestWords (bytes p) ⦄ := by
  unfold words
  apply spec_mono (core.array.from_fn.spec_stateless 4#usize
    (words.closure.Insts.CoreOpsFunctionFnMutTupleUsizeU64 4#usize) p
    (post := fun j z => z.1.val = low 8 ((bytes p).drop (8*j)) ∧ z.2 = p)
    (one_word p len) (fun _ _ h => h.2))
  intro a h
  have count : a.val.length = 4 := a.property
  apply List.ext_getElem
  · simp [PathWords.limbs, PathWords.digestWords]
  · intro j hj _
    have lt : j < a.val.length := by simpa [PathWords.limbs] using hj
    have point : a.val[j].val = low 8 ((bytes p).drop (8*j)) := (h j lt).1
    simp only [PathWords.limbs,List.getElem_map,point]
    have range : j < 4 := by omega
    have cases : j = 0 ∨ j = 1 ∨ j = 2 ∨ j = 3 := by omega
    rcases cases with rfl | rfl | rfl | rfl <;> rfl

def voteIdentity (statement : Bytes) : Bytes :=
  identityDigest ("crosslink_zkp_epoch 2026-12-18 identity v1".toUTF8.data.toList) (statement.take 76)

structure Matches (ctx : RustInstance.Instance) (st rows hints : Bytes) : Prop where
  key : PathWords.limbs ctx.key = PathWords.digestWords (voteIdentity st)
  paths : PathVector.view ctx.paths =
    Compact.Portable.PathReader.model rows hints (PathInput.markedSeats st) 0
  seed : Driver.seed st rows hints = some (rootBytes ctx.seed)

theorem input_capacity {statement payload rows hints tail : Bytes}
    (admitted : Read.parts statement payload = some (rows, hints, tail)) :
    (statement ++ (rows ++ hints)).length ≤ 1048576 := by
  obtain ⟨valid, rowsLen, hintsLen, _⟩ := Read.parts_layout admitted
  have limit := valid.2.2.2.2.2.1
  have count : Pilot.count statement (Pilot.u16 statement 76) ≤ Pilot.u16 statement 76 := by
    suffices ∀ n, Pilot.count statement n ≤ n from this _
    intro n
    unfold Pilot.count
    calc
      _ ≤ ∑ _i ∈ Finset.range n, (1 : Nat) :=
        Finset.sum_le_sum (fun i _ => by split <;> omega)
      _ = n := by simp
  simp only [List.length_append, valid.1, rowsLen, hintsLen]
  omega

theorem identity_words (raw : Slice U8) (st : statement.Statement)
    (size : (bytes raw).length = 238) (parsed : Decode.Matches (bytes raw) (flatten st)) :
    (do let id ← statement.Vote.identity st.context.vote
        words 4#usize id.to_slice) ⦃ out =>
      PathWords.limbs out = PathWords.digestWords (voteIdentity (bytes raw)) ⦄ := by
  apply spec_bind (identity st.context.vote)
  intro digest value
  apply spec_mono (words_key _ (by simp))
  intro out wordsEq
  have materialLength : (voteMaterial st.context.vote).length = 76 := by
    simp [voteMaterial]
  have material : voteMaterial st.context.vote = (bytes raw).take 76 := by
    rw [← canonical_eq (bytes raw) st size parsed]
    simp only [canonical, List.append_assoc]
    exact (List.take_left' materialLength).symm
  change PathWords.limbs out = PathWords.digestWords (identityDigest _ _)
  rw [wordsEq, ← material, ← value]
  simp [bytes, Array.to_slice, Slice.from_val, rootBytes]

private theorem same_slice {a b : Slice U8} (h : bytes a = bytes b) : a = b := by
  have recover (x : Slice U8) :
      (bytes x).map (fun b => (⟨b.toBitVec⟩ : U8)) = x.val := by
    simp [bytes, Function.comp_def]
  apply Slice.ext
  exact (recover a).symm.trans (h ▸ recover b)

theorem admitted (raw rows hints tail : Slice U8) (st : statement.Statement)
    (parsed : Decode.Matches (bytes raw) (flatten st))
    (valid : Read.parts (bytes raw) (bytes rows ++ bytes hints ++ bytes tail) =
      some (bytes rows, bytes hints, bytes tail)) :
    construct st rows hints ⦃ out =>
      ∃ ctx, out = some ctx ∧ Matches ctx (bytes raw) (bytes rows) (bytes hints) ⦄ := by
  have admissible := (Read.parts_layout valid).1
  obtain ⟨_, hc, rfl⟩ := Driver.returns (context st parsed admissible)
  obtain ⟨_, hp, v, rfl, view⟩ := Driver.returns (paths raw rows hints tail st parsed valid)
  obtain ⟨k, hk, keybytes⟩ := Driver.returns (identity_words raw st admissible.1 parsed)
  obtain ⟨encoded, hw, same⟩ := Driver.returns (encode st)
  have canon : encoded.to_slice = raw := same_slice (same.trans (canonical_eq _ st admissible.1 parsed))
  obtain ⟨seed, hs, seedEq⟩ := Driver.returns (Driver.seed_checked raw rows hints)
  have existsSeed := input_capacity valid
  rw [Driver.seed, ite_eq_left existsSeed] at seedEq
  cases seed with
  | none => simp at seedEq
  | some seed =>
    obtain ⟨root, heval, value⟩ := Driver.returns (identity st.context.vote)
    rw [heval, bind_ok] at hk
    simp only [construct, v5.Solver.Insts.Rust_instanceV5BindingReplayStatementInstance.instance,
      v5.instance, hc, RustInstance.typed.Error.msg, core.result.Result.map_err,
      core.result.Result.Insts.CoreOpsTry.branch, lift, hp, heval, hk, hw, canon,
      RustInstance.typed.statement_hash, hs, RustInstance.core.option.Option.ok_or_else,
      RustInstance.core.result.Result.ok, bind_ok, spec_ok]
    refine ⟨_, rfl, keybytes, view, ?_⟩
    unfold Driver.seed
    rw [ite_eq_left existsSeed]
    exact seedEq.symm

end NamedRoster.Instance
