module
import all Init.Control.State
import all Init.Control.Option
public import NativeLeafNodes
public import NativeClimb
public import RootHistory
public import MerkleRebuild
public import ReadCapture

/-! The ordered leaf fetch and the sparse authentication traversal are
    the complete sequence of back reads, before the checked root guard. -/
@[expose] public section
namespace Compact.Portable.ReaderOpening
open Aeneas Aeneas.Std Result WP RustNonce RustPilot ReaderNonce ReaderTranscript
open FlatSpec FlatProtocol MerkleFrontier

set_option maxHeartbeats 1250000
set_option maxRecDepth 2048

abbrev Sample := List Node × Trace

def leafImages (v : FlatProtocol.Level) (rows : List Node) :=
  rows.map (image (v.folds == 6) v.words)

def inspect {M : Type → Type} [Monad M] (read : Nat → M Bytes)
    (v : FlatProtocol.Level) (qs : List Nat) : M Sample := do
  let rows ← fetch (read (8*v.words)) (positions qs)
  let trace ← visit (read 32) parentHash v.depth (leafImages v rows)
  pure (rows,trace)

def observe (v : FlatProtocol.Level) (qs : List Nat) :=
  inspect ReaderLeaves.back v qs

theorem observe_run (v : FlatProtocol.Level) (qs : List Nat) (before : Bytes) :
    (observe v qs).run before =
      ((ReaderLeaves.pull v.words (positions qs)).run before).bind (fun a =>
        ((visit ReaderMerkle.back parentHash v.depth (leafImages v a.1)).run a.2).map
          (fun b => ((a.1,b.1),b.2))) := by
  simp only [observe,inspect,StateT.run_bind]
  change ((ReaderLeaves.pull v.words (positions qs)).run before).bind _ = _
  cases h : (ReaderLeaves.pull v.words (positions qs)).run before with
  | none => rfl
  | some a =>
    change ((visit ReaderMerkle.back parentHash v.depth (leafImages v a.1)).run a.2).bind
      (fun b => some ((a.1,b.1),b.2)) = _
    rw [Option.bind_some]
    cases (visit ReaderMerkle.back parentHash v.depth (leafImages v a.1)).run a.2 <;> rfl

theorem pad_eq (g : Shape) (v : FlatProtocol.Level) (member : v ∈ levels g) :
    (!v.final && v.folds == 6) = (v.folds == 6) := by
  have lengths : (queries g.mu).length ≠ 1 := by
    unfold queries
    split <;> decide
  obtain ⟨⟨_,i⟩,_,rfl⟩ := List.mem_map.mp member
  by_cases h : i = 0 <;> simp [h,Ne.symm lengths]

theorem width_eq (g : Shape) (v : FlatProtocol.Level) (member : v ∈ levels g) :
    ReadStore.width v = (if v.folds == 6 then 64 else v.words) := by
  rw [ReadStore.width,pad_eq g v member]

theorem width_fit (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024)
    (v : FlatProtocol.Level) (member : v ∈ levels (shape k)) :
    v.words ≤ ReadStore.width v := by
  rw [width_eq _ v member]
  exact width_bound _ (ReaderLevel.signer_bounds k lo hi).2.2 v member

theorem collect (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024)
    (v : FlatProtocol.Level) (member : v ∈ levels (shape k)) (t : T) (bounded : Bounded t)
    (queries : Slice U64) (w p : Usize)
    (length : w.val = v.words) (pad : p.val = ReadStore.width v) :
    (do
      let sorted ← transcript.Transcript.merkle_positions queries
      transcript.Transcript.merkle_leaves t sorted w p) ⦃ out =>
      ReaderLeaves.Exit t v.words (ReadStore.width v) (v.folds == 6)
        (ReaderLeaves.keys queries.val) out ⦄ := by
  apply spec_bind (ReaderOrder.native_sort queries)
  intro sorted order
  have h := ReaderLeaves.supported t bounded sorted w p k lo hi v member _
    order length pad
  rw [pad,pad_eq _ v member] at h
  exact h

structure Record (t u : T) (rows : ReaderPaths.Rows) (v : FlatProtocol.Level)
    (qs : List Nat) (raw : List Node) (history : List (List Node)) : Prop where
  order : indices raw = positions qs
  sizes : ∀ r ∈ raw, r.2.length = 8*v.words
  answer : ReaderPaths.payload v.words (ReadStore.width v) rows = qs.map (pick raw)
  stored : ∃ z, ReaderMerkle.Kept t z ∧
    ReaderPaths.Write z (paths v.words (ReadStore.width v) raw history qs) (rows,u)

def Matches (t : T) (root : Root) (top : List Node) : Prop :=
  t.checked = false ∨ top = [(0,rootBytes root)]

def Exit (t : T) (root : Root) (v : FlatProtocol.Level) (qs : List Nat)
    (out : Reply ReaderPaths.Rows) : Prop :=
  let seen := (observe v qs).run (bytes t.proof)
  match out.1 with
  | .Err e => ReaderMerkle.Kept t out.2 ∧
    ((e = .ProofExhausted ∧ seen = none) ∨
     (e = .MerkleRootMismatch ∧ ∃ raw top history,
       seen = some ((raw,top,history),bytes out.2.proof) ∧ ¬ Matches t root top))
  | .Ok rows => ∃ raw top history,
      seen = some ((raw,top,history),bytes out.2.proof) ∧ Matches t root top ∧
      Record t out.2 rows v qs raw history

end Compact.Portable.ReaderOpening
