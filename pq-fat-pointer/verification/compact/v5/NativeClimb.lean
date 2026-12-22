module
import all MerklePull
import all Init.Control.State
import all Init.Control.Option
public import NativeParents
public import MerkleVisit
public import MerklePull

/-! Recover the ordered pairing history from the native suffix reader. -/
@[expose] public section
namespace Compact.Portable.ReaderMerkle
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol RustNonce ReaderNonce MerkleFrontier
set_option maxHeartbeats 1200000

theorem pull_filled (rs : List Request) (p tail : Bytes) (ps : List Branch)
    (read : (pull rs).run p = some (ps,tail)) :
    List.Forall₂ Fills rs ps := by
  induction rs generalizing p ps tail with
  | nil =>
    simp [pull] at read
    rw [read.1]
    exact .nil
  | cons r rs ih =>
    cases peer : r.peer with
    | some y =>
      rw [supplied_pull _ _ _ _ peer] at read
      cases run : (pull rs).run p with
      | none => simp [run] at read
      | some packed =>
        obtain ⟨qs,left⟩ := packed
        simp [run] at read
        rw [← read.1]
        exact .cons ⟨y,Or.inr peer,rfl⟩ (ih _ _ _ run)
    | none =>
      rw [absent_pull _ _ _ peer] at read
      cases cut : TapeCursor.cutBack p 32 with
      | none => simp [cut] at read
      | some part =>
        obtain ⟨b,left⟩ := part
        cases run : (pull rs).run left with
        | none => simp [cut,run] at read
        | some packed =>
          obtain ⟨qs,rest⟩ := packed
          simp [cut,run] at read
          rw [← read.1]
          exact .cons ⟨b,Or.inl peer,rfl⟩ (ih _ _ _ run)


abbrev Levels := alloc.vec.Vec Table
abbrev Climb := ReaderTranscript.Reply (Table × Levels)

def images (levels : Levels) : List (List Node) :=
  levels.val.map (fun v => nodes v.val)

def traversed (t : T) (start : Table) (count : Nat) :=
  (visit back parentHash count (nodes start.val)).run (bytes t.proof)

def ClimbExit (t : T) (start : Table) (count : Nat) (prior : Levels)
    (out : Climb) : Prop :=
  Kept t out.2 ∧ match out.1 with
  | .Err e => e = .ProofExhausted ∧ traversed t start count = none
  | .Ok (top,levels) => ∃ later,
      traversed t start count = some ((nodes top.val,later),bytes out.2.proof) ∧
      images levels = images prior ++ later ∧
      History parentHash count (nodes start.val) (nodes top.val) later

theorem traverse_step (start : Table) (c : Bytes) (n : Nat) :
    (visit back parentHash (n+1) (nodes start.val)).run c =
    ((pull (scan (nodes start.val))).run c).bind (fun (ps,tail) =>
      ((visit back parentHash n (ps.map (compress parentHash))).run tail).map
        (fun ((top,levels),left) => ((top,ps.flatMap entries :: levels),left))) := by
  rw [visit]
  unfold pull
  simp only [StateT.run_bind]
  cases eq : ((scan (nodes start.val)).mapM (fill back)).run c with
  | none => rfl
  | some p =>
    obtain ⟨ps,tail⟩ := p
    cases step : (visit back parentHash n (ps.map (compress parentHash))).run tail <;> simp [step]


theorem climb_loop (t : T) (bound : ReaderTranscript.Bounded t) (start : Table)
    (room : 2*start.val.length ≤ Usize.max) (prior : Levels) (height i : Usize)
    (n : Nat) (endIndex : i.val + n = height.val)
    (acc : prior.val.length = i.val) :
    transcript.Transcript.merkle_climb_loop t start height prior i ⦃ out =>
      ClimbExit t start n prior out ⦄ := by
  induction n generalizing t start prior i with
  | zero =>
    have stop : ¬ i < height := by scalar_tac
    rw [transcript.Transcript.merkle_climb_loop,ite_eq_right stop,spec_ok]
    exact ⟨Kept.refl t bound,[],rfl,by simp,.root _⟩
  | succ n ih =>
    have step : i < height := by scalar_tac
    rw [transcript.Transcript.merkle_climb_loop,ite_eq_left step]
    have source : (start.deref).val = start.val := by
      rw [alloc.vec.Vec.deref,Slice.from_val]
    have carry := level_pull t bound start.deref (by rw [source]; exact room)
    rw [source] at carry
    apply spec_bind carry
    rintro ⟨status,u⟩ read
    cases status with
    | Err err =>
      obtain ⟨same,bad,stop⟩ := read
      simp only [uncurry_apply_pair,core.result.Result.Insts.CoreOpsTry.branch,bind_ok,
        core.result.Result.Insts.CoreOpsTry_traitFromResidualResult.from_residual,core.convert.FromSame.from]
      change Aeneas.Std.bind
        (Aeneas.Std.bind (ok err) (fun e => ok (.Err e : core.result.Result (Table × Levels) TranscriptVerifierError)))
        (fun r => (ok (r,u) : Result Climb)) ⦃ out => ClimbExit t start (n+1) prior out ⦄
      rw [bind_ok,bind_ok,spec_ok]
      exact ⟨same,bad,by simp [traversed,traverse_step,stop]⟩
    | Ok table =>
      obtain ⟨same,ps,pulled,rows⟩ := read
      simp only [List.nil_append] at rows
      have data : table.deref.val = table.val := by
        rw [alloc.vec.Vec.deref,Slice.from_val]
      have pair := native_parents table.deref ps (by rw [data]; exact rows)
      simp only [uncurry_apply_pair,core.result.Result.Insts.CoreOpsTry.branch,bind_ok]
      change (do
        let child ← transcript.Transcript.merkle_parent_nodes table.deref
        let lv ← prior.push table
        let ix ← i + 1#usize
        transcript.Transcript.merkle_climb_loop u child height lv ix) ⦃ out =>
          ClimbExit t start (n+1) prior out ⦄
      apply spec_bind pair
      intro next ⟨image,count⟩
      have filled := pull_filled _ _ _ _ pulled
      have full : Digests (nodes start.val) := by
        intro a h
        obtain ⟨e,_,rfl⟩ := List.mem_map.mp h
        simp [node]
      have size := (scan_size (nodes start.val) full).1
      have needed : 2 * next.val.length ≤ Usize.max := by
        rw [count,← filled.length_eq]
        have base : (nodes start.val).length = start.val.length := by simp [nodes]
        omega
      apply spec_bind (alloc.vec.Vec.push_spec prior table (by
        rw [acc]
        have limit : height.val ≤ Usize.max := by scalar_tac
        omega))
      intro kept add
      step as ⟨j,hj⟩
      apply spec_mono (ih u same.limit next needed kept j (by omega) (by
        simp [add,acc,hj]))
      rintro ⟨status,z⟩ ⟨fixed,last⟩
      refine ⟨same.trans fixed,?_⟩
      cases status with
      | Err e =>
        obtain ⟨eq,quit⟩ := last
        refine ⟨eq,?_⟩
        unfold traversed at quit ⊢
        rw [traverse_step,pulled,Option.bind_some]
        simp only [image] at quit
        simp [output,quit]
      | Ok ok =>
        obtain ⟨top,levels⟩ := ok
        obtain ⟨future,run,more,history⟩ := last
        refine ⟨ps.flatMap entries :: future,?_,?_,?_⟩
        · unfold traversed at run ⊢
          rw [traverse_step,pulled,Option.bind_some]
          simp only [image] at run
          simp [output,run]
        · rw [more]
          simp [images,add,rows,List.append_assoc]
        · rw [image] at history
          exact .step filled history


theorem native_climb (t : T) (bound : ReaderTranscript.Bounded t)
    (start : Table) (room : 2*start.val.length ≤ Usize.max) (height : Usize) :
    transcript.Transcript.merkle_climb t start height ⦃ out =>
      Kept t out.2 ∧ match out.1 with
      | .Err e => e = .ProofExhausted ∧ traversed t start height.val = none
      | .Ok (top,levels) =>
        traversed t start height.val = some ((nodes top.val,images levels),bytes out.2.proof) ∧
        History parentHash height.val (nodes start.val) (nodes top.val) (images levels) ⦄ := by
  unfold transcript.Transcript.merkle_climb
  apply spec_mono (climb_loop t bound start room (alloc.vec.Vec.with_capacity Table height)
    height 0#usize height.val (by simp) rfl)
  rintro ⟨status,u⟩ ⟨st,res⟩
  refine ⟨st,?_⟩
  cases status with
  | Err e => exact res
  | Ok v =>
    obtain ⟨top,levels⟩ := v
    obtain ⟨later,run,record,history⟩ := res
    have h : images levels = later := by
      simpa [images,alloc.vec.Vec.with_capacity,alloc.vec.Vec.new] using record
    change traversed t start height.val = some ((nodes top.val,images levels),bytes u.proof) ∧
      History parentHash height.val (nodes start.val) (nodes top.val) (images levels)
    rw [h]
    exact ⟨run,history⟩

end Compact.Portable.ReaderMerkle
