module
import all TapeBufferReader
public import NativeContext
public import NativeVoteIdentity
public import NativeEncode
public import NativeWords

/-!
A native instance has exactly four identity words, one path per selected
signer in ascending position order, and a seed computed from the very same
statement, disclosed roster and hint bytes. The constructor does not solve
or check the equations.
-/
@[expose] public section
namespace Compact.Portable.NativeInstance
open Aeneas Aeneas.Std Result WP RustPilot RustInstance FlatSpec FlatProtocol FlatContract
set_option maxHeartbeats 1800000
set_option maxRecDepth 4096

structure Matches (ctx : RustInstance.Instance) (i : Input) : Prop where
  key : PathWords.limbs ctx.key = PathWords.digestWords i.s.vote.identity.val
  count : ctx.paths.val.length = i.s.signers.card
  paths : PathVector.view ctx.paths = PathReader.expected i
  ordered : (PathVector.view ctx.paths).map PathReader.recover = PathReader.inputs i
  seed : rootBytes ctx.seed = Hash.hash "flat/input" (Standard.contents (i.st,i.rows,i.hints))

theorem paths (i : Input) (st : statement.Statement) (h : ReaderDecode.Matches (flatten st) i.s) :
    v5.paths.read_vec (core.convert.num.FromUsizeU16.from st.context.seats) st.context.bitmap i.rows i.hints
      ⦃ result => ∃ v, result = .Ok v ∧ v.val.length = i.s.signers.card ∧
        PathVector.view v = PathReader.expected i ∧
          (PathVector.view v).map PathReader.recover = PathReader.inputs i ⦄ := by
  unfold v5.paths.read_vec
  apply spec_bind (PathVector.admitted i (flatten st) h _
    (core.convert.num.FromUsizeU16.from_val_eq st.context.seats))
  rintro _ ⟨v,rfl,rest⟩
  exact (spec_ok _).mpr ⟨v,rfl,rest⟩

theorem wire (i : Input) (st : statement.Statement) (h : ReaderDecode.Matches (flatten st) i.s) :
    compact.encode st ⦃ raw => raw.to_slice = i.st ⦄ := by
  apply spec_mono (encode st)
  intro raw hs
  exact Binding.slice_eq (hs.trans (h.encode_eq.trans i.statement.symm))

theorem key (i : Input) (st : statement.Statement) (h : ReaderDecode.Matches (flatten st) i.s) :
    (do let id ← statement.Vote.identity st.context.vote
        words 4#usize id.to_slice)
      ⦃ k => PathWords.limbs k = PathWords.digestWords i.s.vote.identity.val ⦄ := by
  have he : typed st = i.s := TypedStatement.exact_fields.mpr h
  rw [identity,he,bind_ok]
  apply spec_mono (words_key _ (by simp))
  intro a ha
  exact ha.trans (congrArg PathWords.digestWords (by
    simp [asRoot,bytes,Array.to_slice,Function.comp_def]))

theorem admitted (i : Input) (st : statement.Statement)
    (h : ReaderDecode.Matches (flatten st) i.s) :
    construct st i.rows i.hints ⦃ out => ∃ ctx, out = some ctx ∧ Matches ctx i ⦄ := by
  obtain ⟨_,hc,rfl⟩ := TapeBufferReader.found (context i st h)
  obtain ⟨_,hp,v,rfl,count,view,ordered⟩ := TapeBufferReader.found (paths i st h)
  obtain ⟨k,hk,keybytes⟩ := TapeBufferReader.found (key i st h)
  rw [identity,bind_ok] at hk
  obtain ⟨raw,hw,canon⟩ := TapeBufferReader.found (wire i st h)
  obtain ⟨_,hs,seed,rfl,digest⟩ := TapeBufferReader.found
    (Standard.statement_hash i.st i.rows i.hints (input_cap i))
  simp only [construct,v5.Solver.Insts.Rust_instanceV5BindingReplayStatementInstance.instance,
    v5.instance,hc,RustInstance.typed.Error.msg,core.result.Result.map_err,
    core.result.Result.Insts.CoreOpsTry.branch,lift,hp,identity,hk,hw,canon,
    RustInstance.typed.statement_hash,hs,RustInstance.core.option.Option.ok_or_else,
    RustWalk.core.option.Option.ok_or_else,RustInstance.core.result.Result.ok,
    RustWalk.core.result.Result.ok,bind_ok,spec_ok]
  exact ⟨_,rfl,keybytes,count,view,ordered,digest⟩

/-- The model fixes all data of a successful constructor call. -/
theorem unique {i : Input} {a b : RustInstance.Instance} (x : Matches a i) (y : Matches b i) :
    a = b := by
  have paths := PathVector.view_injective (x.paths.trans y.paths.symm)
  have seed := ReadStore.root_inj (x.seed.trans y.seed.symm)
  have key : a.key = b.key := by
    rw [Array.eq_iff]
    exact List.map_injective_iff.mpr (fun _ _ h => UScalar.eq_of_val_eq h)
      (x.key.trans y.key.symm)
  cases a
  cases b
  simp_all

theorem exact_ctx (i : Input) (st : statement.Statement)
    (h : ReaderDecode.Matches (flatten st) i.s) (ctx : RustInstance.Instance) :
    construct st i.rows i.hints = ok (some ctx) ↔ Matches ctx i := by
  constructor
  · intro same
    have result := admitted i st h
    rw [same,spec_ok] at result
    obtain ⟨v,eq,hv⟩ := result
    rw [Option.some.inj eq]
    exact hv
  · intro hc
    obtain ⟨_,formed,v,rfl,hv⟩ := TapeBufferReader.found (admitted i st h)
    rw [formed,unique hv hc]

theorem build (i : Input) :
    ∃ st ctx, decode i.st = ok (some st) ∧ construct st i.rows i.hints = ok (some ctx) ∧
      typed st = i.s ∧ Matches ctx i := by
  obtain ⟨_,raw,st,rfl,h⟩ := TapeBufferReader.found (decode_encoded i)
  obtain ⟨_,formed,ctx,rfl,exactCtx⟩ := TapeBufferReader.found (admitted i st h)
  exact ⟨st,ctx,raw,formed,TypedStatement.exact_fields.mpr h,exactCtx⟩

end Compact.Portable.NativeInstance
