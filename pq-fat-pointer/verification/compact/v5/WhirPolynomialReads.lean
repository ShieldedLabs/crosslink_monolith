module
import all TapeBufferReader
public import RustCheckedReads.Funs
public import WhirRounds

/-! The three-coefficient reader consumes c0 and c2 separately, then draws
    one challenge and evaluates the polynomial in reverse coefficient order.
    Either failed read preserves the error and that read's output cursor. -/
@[expose] public section
namespace Compact.Portable.WhirPolynomial
open Aeneas Aeneas.Std Result WP RustPilot alloc.vec
open FlatProtocol FlatProtocol.Algebra WhirFlow ScalarBridge WhirBatch RustCheckedReads
set_option maxHeartbeats 2100000
set_option maxRecDepth 2500

abbrev Coeffs := Vec field.E

def asPoint (xs : Coeffs) : VectorE :=
  Vec.from (xs.val.map field.unpack) (by rw [List.length_map]; exact xs.property)

theorem point_map (xs : Coeffs) :
    point (asPoint xs) = xs.val.map (scalar ∘ field.unpack) := by
  simp only [point,asPoint,Vec.from_val,List.map_map]

variable {t u v : ReaderNonce.T} {e : WhirFlow.Error}
  {claim : E} {n i : Usize} {xs : Coeffs}

theorem constant_error (more : i < n)
    (fail : RustNonce.transcript.Transcript.next_scalar t = ok (.Err e,u)) :
    checked_reads.quadratic_loop t (field.pack claim) n xs i = ok (.Err e,u) := by
  rw [checked_reads.quadratic_loop,ite_eq_left more]
  simp [transcript.Transcript.next_scalar,fail,
    core.result.Result.Insts.CoreOpsTry.branch,
    core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual,
    core.convert.FromSame.from]

theorem tail_error (more : i < n) (a : ReaderNonce.E)
    (first : RustNonce.transcript.Transcript.next_scalar t = ok (.Ok a,u))
    (fail : RustNonce.transcript.Transcript.next_scalars u 1#usize = ok (.Err e,v)) :
    checked_reads.quadratic_loop t (field.pack claim) n xs i = ok (.Err e,v) := by
  rw [checked_reads.quadratic_loop,ite_eq_left more]
  simp [transcript.Transcript.next_scalar,transcript.Transcript.next_scalars,
    first,fail,core.result.Result.Insts.CoreOpsTry.branch,
    core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual,
    core.convert.FromSame.from]

theorem unpack_pack (y : E) : field.unpack (field.pack y) = y := rfl
theorem unpack_native (y : ReaderNonce.E) :
    field.unpack (field.nativeWord y) = element y := rfl

theorem round (t : ReaderNonce.T) (claim : E) (n i : Usize) (xs : Coeffs)
    (more : i.val < n.val) (size : xs.val.length = i.val)
    (r : Round) (p : WhirFlow.Input) (es : List Event)
    (pending : Progress p t (WhirTape.encode r ++ es)) :
    ∃ ys y b j, checked_reads.quadratic_loop t (field.pack claim) n xs i =
        checked_reads.quadratic_loop b (field.pack y) n ys j ∧
      j.val = i.val + 1 ∧ ys.val.length = j.val ∧
      point (asPoint ys) = point (asPoint xs) ++ [r.t] ∧
      scalar y = poly [r.a,scalar claim ^^^ r.c,r.c] r.t ∧ Progress p b es := by
  obtain ⟨a,u,read,ha,after⟩ := value pending
  obtain ⟨cs,v,tail,hc,_,afterTail⟩ := scalars (n := 1#usize) after
    (WhirTape.parse_values [r.c] (.challenge r.t :: es))
  obtain ⟨x,b,draw,hx,next⟩ := sample afterTail
  have len : cs.val.length = 1 := by
    simpa [point,vector,Vec.from_val] using congrArg List.length hc
  obtain ⟨c,single⟩ := List.length_eq_one_iff.mp len
  have constant : scalar (element c) = r.c := by simpa [point,vector,Vec.from_val,single] using hc
  have stored : (field.nativeVector cs).val = [field.nativeWord c] := by
    simp only [field.nativeVector,Vec.from_val,single,List.map_cons,List.map_nil]
  have good : 0 < (field.nativeVector cs).val.length := by simp only [stored,List.length_cons,List.length_nil]; decide
  obtain ⟨y,idx,hy⟩ := TapeBufferReader.found (Vec.index_usize_spec (field.nativeVector cs) 0#usize good)
  have same : y = field.nativeWord c := by simpa [stored] using hy
  rw [same] at idx
  obtain ⟨ys,push,append⟩ := TapeBufferReader.found
    (Vec.push_spec xs (field.nativeWord x) (by scalar_tac))
  obtain ⟨j,add,hj⟩ := TapeBufferReader.found
    (Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac))
  change j.val = i.val + 1 at hj
  refine ⟨ys,horner [element a,plus claim (element c),element c] (element x),b,j,?_,hj,
    by simp [append,hj,size],?_,?_,next⟩
  · rw [checked_reads.quadratic_loop,ite_eq_left (show i < n from more)]
    simp only [transcript.Transcript.next_scalar,transcript.Transcript.next_scalars,
      transcript.Transcript.sample,read,tail,draw,bind_ok,uncurry_apply_pair,
      core.result.Result.Insts.CoreOpsTry.branch,Vec.index_slice_index,idx,push,add,
      field.E.ZERO,field.E.Insts.CoreOpsArithAddEE.add,field.E.Insts.CoreOpsArithMulEE.mul,
      unpack_pack,unpack_native,add_ok,mul_ok,plus_comm zero (element c),plus_zero]
    rfl
  · simp only [point_map,append,List.map_append,List.map_cons,List.map_nil,Function.comp_apply]
    rw [show field.unpack (field.nativeWord x) = element x from rfl,WhirFlow.agreement,hx]
  · simp only [horner_correct,List.map_cons,List.map_nil,plus_eq,constant,WhirFlow.agreement,ha,hx]


theorem rounds (t : ReaderNonce.T) (claim : E) (n i : Usize) (xs : Coeffs)
    (rs : List Round) (p : WhirFlow.Input) (es : List Event)
    (room : i.val + rs.length = n.val) (size : xs.val.length = i.val)
    (pending : Progress p t (rs.flatMap WhirTape.encode ++ es)) :
    ∃ ys y b, checked_reads.quadratic_loop t (field.pack claim) n xs i =
        ok (.Ok (ys,field.pack y),b) ∧
      point (asPoint ys) = point (asPoint xs) ++ rs.map Round.t ∧
      scalar y = fold rs (scalar claim) ∧ Progress p b es := by
  induction rs generalizing t claim i xs with
  | nil =>
    have done : ¬ i < n := by scalar_tac
    rw [checked_reads.quadratic_loop,ite_eq_right done]
    exact ⟨xs,claim,t,rfl,by simp,rfl,pending⟩
  | cons r rs ih =>
    rw [List.flatMap_cons,List.append_assoc] at pending
    rw [List.length_cons] at room
    obtain ⟨zs,z,u,j,call,step,len,first,hz,next⟩ :=
      WhirPolynomial.round t claim n i xs (by omega) size r p _ pending
    obtain ⟨ys,y,b,later,after,eq,last⟩ := ih u z j zs (by omega) len next
    refine ⟨ys,y,b,call.trans later,by simp [after,first],?_,last⟩
    rw [eq,hz]
    rfl

theorem replay (t : ReaderNonce.T) (claim : E) (n : Usize)
    (rs : List Round) (p : WhirFlow.Input) (es : List Event)
    (len : rs.length = n.val) (pending : Progress p t (rs.flatMap WhirTape.encode ++ es)) :
    ∃ ys y b, checked_reads.quadratic t (field.pack claim) n = ok (.Ok (ys,field.pack y),b) ∧
      point (asPoint ys) = rs.map Round.t ∧ scalar y = fold rs (scalar claim) ∧
      Progress p b es := by
  obtain ⟨ys,y,b,call,seen,eq,last⟩ := rounds t claim n 0#usize (Vec.with_capacity _ n)
    rs p es (by simpa using len) rfl pending
  exact ⟨ys,y,b,call,seen,eq,last⟩

end Compact.Portable.WhirPolynomial
