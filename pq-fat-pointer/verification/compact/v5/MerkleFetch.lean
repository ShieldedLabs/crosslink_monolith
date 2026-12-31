module
import all Init.Control.State
import all Init.Control.Option
public import LeafSchedule
public import MerkleWords
public import MerklePull

/-! Relate the native mutable cursor and leaf vector to the independent
    ordered fetch. A failed row is atomic. Earlier complete rows stay read. -/
@[expose] public section
namespace Compact.Portable.ReaderLeaves
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec RustNonce ReaderNonce ReaderTranscript MerkleFrontier LeafSchedule

set_option maxHeartbeats 1100000

abbrev Keys := alloc.vec.Vec U64
abbrev Entry := U64 × Leaf
abbrev Table := alloc.vec.Vec Entry
abbrev Answer := Nat × List Nat

def keys (xs : List U64) : List Nat := xs.map (fun k => k.val)
def table (v : Table) : List Answer := v.val.map (fun p => (p.1.val,values p.2))
def decoded (w width : Nat) (x : Node) : Answer := (x.1,leafWords w width x.2)

def back (n : Nat) : ReaderMerkle.Pull Bytes := fun tail => TapeCursor.cutBack tail n

def pull (w : Nat) (qs : List Nat) : ReaderMerkle.Pull (List Node) :=
  fetch (back (8*w)) qs

private theorem pull_step (p : Bytes) (w q : Nat) (qs : List Nat) :
    (pull w (q::qs)).run p = (TapeCursor.cutBack p (8*w)).bind (fun y =>
      ((pull w qs).run y.2).map (fun z => ((q,y.1)::z.1,z.2))) := by
  simp only [pull,fetch,List.mapM_cons,LawfulMonad.bind_assoc,pure_bind,StateT.run_bind]
  have run : (back (8*w)).run p = TapeCursor.cutBack p (8*w) := rfl
  rw [run]
  cases TapeCursor.cutBack p (8*w) with
  | none => rfl
  | some y =>
    change ((pull w qs).run y.2).bind (fun z => some ((q,y.1)::z.1,z.2)) =
      ((pull w qs).run y.2).map (fun z => ((q,y.1)::z.1,z.2))
    cases (pull w qs).run y.2 <;> rfl

def Collected (t : T) (w width : Nat) (qs : List Nat) (acc : List Answer)
    (out : Reply Table) : Prop :=
  let n := (bytes t.proof).length
  let step := 8*w
  let used := consumed n step qs.length
  ReaderMerkle.Kept t out.2 ∧
  out.2.path_bytes.val = t.path_bytes.val + used ∧
  bytes out.2.proof = (bytes t.proof).take (n - used) ∧
  match out.1 with
  | .Err e => e = .ProofExhausted ∧ (pull w qs).run (bytes t.proof) = none ∧ n < qs.length * step
  | .Ok v => qs.length * step ≤ n ∧ ∃ rows,
      (pull w qs).run (bytes t.proof) = some (rows, bytes out.2.proof) ∧
      indices rows = qs ∧ (∀ r ∈ rows, r.2.length = step) ∧
      table v = acc ++ rows.map (decoded w width)

theorem done (t : T) (limit : Bounded t) (w width : Nat) (v : Table) :
    Collected t w width [] (table v) (.Ok v,t) := by
  refine ⟨ReaderMerkle.Kept.refl t limit,by simp [consumed],by simp [consumed],?_,
    [],by simp [pull,fetch],rfl,by simp,by simp⟩
  simp

theorem fail (t : T) (limit : Bounded t) (w width q : Nat) (qs : List Nat) (acc : List Answer)
    (small : (bytes t.proof).length < 8*w) :
    Collected t w width (q::qs) acc (.Err .ProofExhausted,t) := by
  refine ⟨ReaderMerkle.Kept.refl t limit,by rw [short _ _ _ small]; simp,by rw [short _ _ _ small]; simp,
    rfl,?_,?_⟩
  · rw [pull_step,TapeCursor.cutBack,ite_eq_right (Nat.not_le_of_gt small)]
    rfl
  · rw [List.length_cons,Nat.succ_mul]
    omega

theorem prepend {t u : T} {w width q : Nat} {qs : List Nat} {acc : List Answer}
    {p : Slice U8} {out : Reply Table}
    (first : BackExit t (8*w) bytes (.Ok p,u))
    (tail : Collected u w width qs (acc ++ [decoded w width (q,bytes p)]) out) :
    Collected t w width (q::qs) acc out := by
  simp only [BackExit] at first
  obtain ⟨cut,amount,limit,sponge,log,mode⟩ := first
  have parts : 8*w ≤ (bytes t.proof).length ∧
      (bytes p).length = 8*w ∧
      bytes u.proof = (bytes t.proof).take ((bytes t.proof).length - 8*w) := by
    unfold TapeCursor.cutBack at cut
    split at cut
    · simp only [Option.some.injEq,Prod.mk.injEq] at cut
      rw [←cut.1,List.length_drop,←cut.2]
      exact ⟨by omega,by omega,rfl⟩
    · contradiction
  obtain ⟨fits,size,rest⟩ := parts
  have left : (bytes u.proof).length = (bytes t.proof).length - 8*w := by
    rw [rest,List.length_take,Nat.min_eq_left (by omega)]
  have kept : ReaderMerkle.Kept t u :=
    ⟨limit,by rw [amount,left]; omega,sponge,log,mode⟩
  obtain ⟨later,used,remaining,result⟩ := tail
  refine ⟨kept.trans later,?_,?_,?_⟩
  · rw [List.length_cons,advance _ _ _ fits,used,amount,left,Nat.add_assoc]
  · rw [List.length_cons,advance _ _ _ fits,remaining,left,rest,List.take_take,
      Nat.min_eq_left (by omega),Nat.sub_add_eq]
  · cases status : out.1 with
    | Err e =>
      rw [status] at result
      obtain ⟨eq,none,shortage⟩ := result
      refine ⟨eq,?_,?_⟩
      · rw [pull_step,cut]
        simp [none]
      · rw [List.length_cons,Nat.succ_mul]
        omega
    | Ok v =>
      rw [status] at result
      obtain ⟨enough,rows,read,order,sizes,eq⟩ := result
      refine ⟨?_,(q,bytes p)::rows,?_,?_,?_,by simp [eq]⟩
      · rw [List.length_cons,Nat.succ_mul]
        omega
      · rw [pull_step,cut]
        simp [read]
      · simp [indices] at order ⊢
        exact order
      · simpa using And.intro size sizes

end Compact.Portable.ReaderLeaves
