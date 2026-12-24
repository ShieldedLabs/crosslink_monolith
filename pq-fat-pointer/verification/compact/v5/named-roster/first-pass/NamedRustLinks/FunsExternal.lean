module
public import NamedRustLinks.Types
public import NamedReduceLayout

/-! Each callback uses the translated implementation except for the evaluation
    handler, supplied separately. The length test models Rust's TryFrom<Vec>.
    The successful unwrap path cannot invoke Debug. -/
@[expose] public section
namespace NamedRustLinks
open Aeneas Aeneas.Std Result alloc.vec HistoricalCompact.Portable
noncomputable section

def embed (ctx : RustInstance.Instance) : Instance := ⟨ctx.key,ctx.paths,ctx.seed⟩
def project (ctx : Instance) : RustInstance.Instance := ⟨ctx.key,ctx.paths,ctx.seed⟩

def ops.log (ctx : Instance) : Result Usize := NamedRoster.Reduction.getters.log (project ctx)
def ops.samples := RustLinksTape.ops.samples
def ops.eq_table_checked := RustEqChecked.eq_table_checked
def ops.verify_dot := @RustLinksTape.verify_dot

def Array.Insts.CoreConvertTryFromVecVec.try_from
    {T : Type _} (_A : Type _) (n : Usize) (v : Vec T) :
    Result (core.result.Result (Std.Array T n) (Vec T)) :=
  if h : v.val.length = n.val then ok (.Ok (Std.Array.from v.val h)) else ok (.Err v)

def ops.F192.Insts.CoreFmtDebug.fmt (_ : ops.F192) (_ : core.fmt.Formatter) :
    Result (core.result.Result Unit core.fmt.Error × core.fmt.Formatter) := fail .panic

abbrev Row := Std.Array ops.F192 18#usize
abbrev Reply := core.result.Result (ops.F192 × Row) ops.VerifierError
abbrev Table := Slice ops.F192 → Result (Vec ops.F192)

class Reader where
  evaluate : Slice ops.Path → Slice ops.F192 → Slice ops.F192 → Row →
    Std.Array U64 4#usize → Table → Result Reply

def ops.evaluate_with [r : Reader] {T : Type _}
    (fn : core.ops.function.Fn T (Slice ops.F192) (Vec ops.F192))
    (paths : Slice ops.Path) (rand point : Slice ops.F192)
    (columns : Row) (key : Std.Array U64 4#usize) (env : T) : Result Reply :=
  r.evaluate paths rand point columns key (fn.call env)

end
end NamedRustLinks
