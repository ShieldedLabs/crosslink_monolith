module
public import WhirBulk
public import RustField.Unit

/-! Composition of the checked host's quadratic transcript reads.
    The three-coefficient, absent-equality branch is the only one used
    in checked.rs. This adapter models those Rust iterator calls in Lean;
    its scalar reads, samples, additions and products are translated code. -/
@[expose] public section
namespace Compact.Portable.WhirFlow
open Aeneas Aeneas.Std Result WP RustPilot FlatProtocol FlatProtocol.Algebra
open ReaderTranscript ScalarBridge RustNonce WhirBatch
set_option maxHeartbeats 1450000
set_option maxRecDepth 2300

abbrev Error := TranscriptVerifierError

/-- The coefficient vector is [constant, claim + singleton sum, tail].
    Evaluate in reverse order starting from zero as in poly_eval. -/
def quadratic (claim a c x : E) : Result E := do
  let sum ← RustField.add zero c
  let middle ← RustField.add claim sum
  let z ← RustField.mul zero x
  let high ← RustField.add z c
  let h ← RustField.mul high x
  let low ← RustField.add h middle
  let l ← RustField.mul low x
  RustField.add l a

theorem quadratic_ok (claim a c x : E) :
    quadratic claim a c x = ok (horner [a,plus claim c,c] x) := by
  simp only [quadratic,mul_ok,add_ok,bind_ok,plus_comm zero c,plus_zero]
  rfl

def one (t : ReaderNonce.T) (claim : E) :
    Result (core.result.Result (E × E) Error × ReaderNonce.T) := do
  let (a,u) ← transcript.Transcript.next_scalar t
  match a with
  | .Err err => ok (.Err err,u)
  | .Ok a =>
    let (ys,v) ← transcript.Transcript.next_scalars u 1#usize
    match ys with
    | .Err err => ok (.Err err,v)
    | .Ok ys =>
      match (vector ys).val with
      | [c] =>
        let (x,w) ← transcript.Transcript.sample v
        let next ← quadratic claim (element a) c (element x)
        ok (.Ok (element x,next),w)
      | _ => fail .panic

theorem one_ok (t : ReaderNonce.T) (claim : E) (r : Round) (p : Input) (es : List Event)
    (pending : Progress p t (WhirTape.encode r ++ es)) :
    ∃ x y u, one t claim = ok (.Ok (x,y),u) ∧ scalar x = r.t ∧
      scalar y = poly [r.a,scalar claim ^^^ r.c,r.c] r.t ∧ Progress p u es := by
  obtain ⟨a,u,read,ha,after⟩ := value pending
  obtain ⟨ys,v,readTail,hc,_,afterTail⟩ := scalars (n := 1#usize) after
    (WhirTape.parse_values [r.c] (.challenge r.t :: es))
  obtain ⟨x,w,draw,hx,next⟩ := sample afterTail
  have len : (vector ys).val.length = 1 := by simpa [point] using congrArg List.length hc
  obtain ⟨c,cs⟩ := List.length_eq_one_iff.mp len
  have tail : scalar c = r.c := by simpa [point,cs] using hc
  refine ⟨element x,horner [element a,plus claim c,c] (element x),w,?_,(agreement x).trans hx,?_,next⟩
  · simp only [one,read,readTail,cs,draw,quadratic_ok,bind_ok,uncurry_apply_pair]
  · simp only [horner_correct,List.map_cons,List.map_nil,agreement,ha,hx,plus_eq,tail]

def repeated : Nat → ReaderNonce.T → E →
    Result (core.result.Result (List E × E) Error × ReaderNonce.T)
  | 0,t,claim => ok (.Ok ([],claim),t)
  | n+1,t,claim => do
    let (head,u) ← one t claim
    match head with
    | .Err err => ok (.Err err,u)
    | .Ok (x,mid) =>
      let (rest,v) ← repeated n u mid
      match rest with
      | .Err err => ok (.Err err,v)
      | .Ok (xs,y) => ok (.Ok (x::xs,y),v)

theorem repeated_ok (t : ReaderNonce.T) (claim : E) (rs : List Round) (p : Input)
    (es : List Event) (pending : Progress p t (rs.flatMap WhirTape.encode ++ es)) :
    ∃ xs y u, repeated rs.length t claim = ok (.Ok (xs,y),u) ∧
      xs.map scalar = rs.map Round.t ∧ scalar y = fold rs (scalar claim) ∧ Progress p u es := by
  induction rs generalizing t claim with
  | nil => exact ⟨[],claim,t,rfl,rfl,rfl,pending⟩
  | cons r rs ih =>
    rw [List.flatMap_cons,List.append_assoc] at pending
    obtain ⟨x,z,b,first,hx,hz,after⟩ := one_ok t claim r p _ pending
    obtain ⟨xs,y,u,last,same,eq,done⟩ := ih b z after
    refine ⟨x::xs,y,u,?_,by simp [hx,same],?_,done⟩
    · simp only [List.length_cons,repeated,first,last,bind_ok,uncurry_apply_pair]
    · rw [eq,hz]; rfl

end Compact.Portable.WhirFlow
