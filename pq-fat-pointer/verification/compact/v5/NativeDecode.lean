module
import all TapeBufferReader
public import RustInstance.Funs
public import TypedStatement
public import PathVector

/-!
The production Solver::decode adapter returns the fields used by the typed
decoder, on every byte slice. It does no vote or proof verification.
-/
@[expose] public section
namespace Compact.Portable.NativeInstance
open Aeneas Aeneas.Std Result WP RustPilot RustInstance
open FlatSpec ReaderDecode
set_option maxHeartbeats 1000000

abbrev decode := v5.Solver.Insts.Rust_instanceV5BindingReplayStatementInstance.decode
abbrev construct := v5.Solver.Insts.Rust_instanceV5BindingReplayStatementInstance.instance

def flatten (st : statement.Statement) : RustDecode.Fields :=
  let v := st.context.vote
  ⟨v.«namespace»,v.tfc_hash,v.height,v.round,st.context.seats,st.context.bitmap,st.roster⟩

def typed (st : statement.Statement) : FlatSpec.Statement :=
  TypedStatement.toStatement (flatten st)

theorem decode_fields (raw : Slice U8) :
    (do let val ← decode raw; ok (val.map flatten)) = RustDecode.statement raw := by
  obtain ⟨out,result,_⟩ := TapeBufferReader.found (statement_exact raw)
  unfold decode v5.Solver.Insts.Rust_instanceV5BindingReplayStatementInstance.decode
    v5.decode_statement v5.decode.statement
  rw [result,bind_ok]
  cases out <;> simp only [Option.map_none,Option.map_some,bind_ok,
    RustInstance.core.option.Option.Insts.CoreOpsTry_traitTry.branch,
    RustInstance.core.option.Option.Insts.CoreOpsTry_traitFromResidualOptionNever.from_residual,
    flatten,decodeFields]

theorem decode_eq (raw : Slice U8) :
    (do let val ← decode raw; ok (val.map typed)) = ok (decodeStatement (bytes raw)) := by
  rw [← TypedStatement.decode_eq,TypedStatement.decode,← decode_fields]
  simp only [Aeneas.Std.bind_assoc, bind_ok, Option.map_map]
  rfl

theorem decode_encoded (i : Input) :
    decode i.st ⦃ out => ∃ st, out = some st ∧ ReaderDecode.Matches (flatten st) i.s ⦄ := by
  obtain ⟨_,result,f,rfl,h⟩ := TapeBufferReader.found (statement_encoded i.st i.s i.statement)
  unfold decode v5.Solver.Insts.Rust_instanceV5BindingReplayStatementInstance.decode
    v5.decode_statement v5.decode.statement
  rw [result,bind_ok]
  simp only [Option.map_some,bind_ok,
    RustInstance.core.option.Option.Insts.CoreOpsTry_traitTry.branch,spec_ok]
  exact ⟨_,rfl,h⟩

theorem dimensions : v5._ = ok () := by
  unfold v5._ v5.paths.ROW v5.paths.HINT RustPaths.ROW RustPaths.HINT compact.ROW HINT
  simp [massert]

end Compact.Portable.NativeInstance
