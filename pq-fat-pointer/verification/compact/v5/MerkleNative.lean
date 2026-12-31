module
public import ReaderBack
public import MerkleBounds

/-! The translated native pairing loop has one mutable level vector.
    Relate its accumulator to the exact ordered bytes of saved entries. -/
@[expose] public section
namespace Compact.Portable.ReaderMerkle
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec RustNonce ReaderNonce ReaderTranscript MerkleFrontier

set_option maxHeartbeats 1100000
set_option maxRecDepth 2048

abbrev Entry := U64 × hash.Digest
abbrev Table := Aeneas.Std.alloc.vec.Vec Entry

def node (e : Entry) : Node := (e.1.val,bytes e.2.to_slice)
def nodes (xs : List Entry) : List Node := xs.map node

def output (r : Reply Table) : Reply (List Node) :=
  match r with
  | (.Ok v,u) => (.Ok (nodes v.val),u)
  | (.Err e,u) => (.Err e,u)

def erase (p : Result (Reply Table)) : Result (Reply (List Node)) := do
  let r ← p
  ok (output r)

/-- Execute the reference scan requests with the actual sibling reader.
    A read failure preserves the native post-state, including any earlier
    successful sibling reads. -/
def replay : List Request → T → List Node → Result (Reply (List Node))
  | [], t, level => ok (.Ok level,t)
  | r :: rs, t, level =>
    match r.peer with
    | some b => replay rs t (level ++ entries (orderPair r.number r.value b))
    | none => do
      let (o,u) ← transcript.Transcript.sibling t
      match o with
      | .Ok b => replay rs u (level ++ entries (orderPair r.number r.value (bytes b.to_slice)))
      | .Err e => ok (.Err e,u)

def advance (t : T) (src : Slice Entry) (level : Table) (i : Usize)
    (index : U64) (value peer : hash.Digest) : Result (Reply Table) := do
  let parity ← index % 2#u64
  if parity = 0#u64 then
    let v ← level.push (index,value)
    let w ← v.push (index ^^^ 1#u64,peer)
    transcript.Transcript.merkle_level_loop t src w i
  else
    let v ← level.push (index ^^^ 1#u64,peer)
    let w ← v.push (index,value)
    transcript.Transcript.merkle_level_loop t src w i

def missing (t : T) (src : Slice Entry) (level : Table) (i : Usize)
    (index : U64) (value : hash.Digest) : Result (Reply Table) := do
  let (r,u) ← transcript.Transcript.sibling t
  let cf ← core.result.Result.Insts.CoreOpsTry.branch r
  match cf with
  | core.ops.control_flow.ControlFlow.Continue b => advance u src level i index value b
  | core.ops.control_flow.ControlFlow.Break residual =>
    let r1 ← core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual
      Table (core.convert.FromSame TranscriptVerifierError) residual
    ok (r1,u)

private theorem pushes (level : Table) (a b : Entry)
    (room : level.val.length + 2 ≤ Usize.max) :
    ∃ v w, level.push a = ok v ∧ v.push b = ok w ∧
      nodes w.val = nodes level.val ++ [node a,node b] ∧
      w.val.length = level.val.length + 2 := by
  obtain ⟨v,hv,eq⟩ := found (alloc.vec.Vec.push_spec level a (by omega))
  obtain ⟨w,hw,eq'⟩ := found (alloc.vec.Vec.push_spec v b
    (by rw [eq,List.length_append]; simp; omega))
  exact ⟨v,w,hv,hw,by simp [nodes,eq',eq],by simp [eq',eq]⟩

theorem advanced (t : T) (src : Slice Entry) (level : Table) (i : Usize)
    (index : U64) (value peer : hash.Digest) (room : level.val.length + 2 ≤ Usize.max) :
    ∃ w : Table,
      advance t src level i index value peer =
        transcript.Transcript.merkle_level_loop t src w i ∧
      nodes w.val = nodes level.val ++ entries (orderPair index.val (bytes value.to_slice)
        (bytes peer.to_slice)) ∧ w.val.length = level.val.length + 2 := by
  obtain ⟨parity,rem,m⟩ := found (U64.rem_spec index
    (by decide : (2#u64).val ≠ 0))
  rw [advance,rem,bind_ok,entries_order]
  by_cases even : parity = 0#u64
  · have low : index.val % 2 = 0 := by rw [even] at m; exact m.symm
    obtain ⟨v,w,hv,hw,eq,n⟩ := pushes level (index,value) (index ^^^ 1#u64,peer) room
    refine ⟨w,?_,?_,n⟩
    · simp [even,hv,hw]
    · simp [eq,low,node,UScalar.val_xor]
  · have odd : index.val % 2 ≠ 0 := by
      intro eq
      apply even
      apply UScalar.eq_of_val_eq
      exact m.trans eq
    obtain ⟨v,w,hv,hw,eq,n⟩ := pushes level (index ^^^ 1#u64,peer) (index,value) room
    refine ⟨w,?_,?_,n⟩
    · simp [even,hv,hw]
    · simp [eq,odd,node,UScalar.val_xor]

def Resume (src : Slice Entry) (i : Usize) (n : Nat) (rs : List Request) : Prop :=
  ∀ (t : T) (w : Table), w.val.length = n →
    erase (transcript.Transcript.merkle_level_loop t src w i) = replay rs t (nodes w.val)

theorem known_step (t : T) (src : Slice Entry) (level : Table) (i : Usize)
    (index : U64) (value peer : hash.Digest) (rs : List Request)
    (room : level.val.length + 2 ≤ Usize.max)
    (next : Resume src i (level.val.length + 2) rs) :
    erase (advance t src level i index value peer) =
      replay (⟨index.val,bytes value.to_slice,some (bytes peer.to_slice)⟩ :: rs)
        t (nodes level.val) := by
  obtain ⟨w,eq,h,n⟩ := advanced t src level i index value peer room
  rw [eq,next t w n,h]
  rfl

theorem missing_step (t : T) (src : Slice Entry) (level : Table) (i : Usize)
    (index : U64) (value : hash.Digest) (rs : List Request)
    (room : level.val.length + 2 ≤ Usize.max)
    (next : Resume src i (level.val.length + 2) rs) :
    erase (missing t src level i index value) =
      replay (⟨index.val,bytes value.to_slice,none⟩ :: rs) t (nodes level.val) := by
  simp only [missing,erase,replay,Aeneas.Std.bind_assoc]
  congr 1
  funext z
  rcases z with ⟨b | e,u⟩
  · simp [core.result.Result.Insts.CoreOpsTry.branch]
    exact known_step u src level i index value b rs room next
  · simp [core.result.Result.Insts.CoreOpsTry.branch,
      core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual,
      core.convert.FromSame.from,output]

end Compact.Portable.ReaderMerkle
