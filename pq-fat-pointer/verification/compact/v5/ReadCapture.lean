module
import all Init.Control.State
import all Init.Control.Option
public import ReadBinding
public import MerkleRoute
public import MerklePull
public import MerkleLeafImage

/-!
Reconstruct the native Read contents from the complete suffix and the
independent successful event stream. The event stream carries unpadded
rows, but not the sibling digests. Replay the shared back tokens for those.
This is a storage projection. It does not check Fiat–Shamir or equations.
-/
@[expose] public section
namespace Compact.Portable.ReadStore
open FlatSpec FlatProtocol
set_option maxHeartbeats 780000

def wordsOf : Event → List Scalar
  | .value x | .nonce x => [x]
  | .digest d => let h := TapeDigest.halves d
                 [TapeScalar.pack h.1, TapeScalar.pack h.2]
  | _ => []

def consumed : Event → Nat
  | .value _ | .nonce _ => 24
  | .digest _ => 32
  | _ => 0

def width (v : FlatProtocol.Level) :=
  if !v.final && v.folds == 6 then 64 else v.words

abbrev Pull := StateT Bytes Option

def back (n : Nat) : Pull Bytes := fun tail => TapeCursor.cutBack tail n

open Aeneas Aeneas.Std WP RustPilot in
theorem capture_leaves (t : ReaderNonce.T) (bound : ReaderTranscript.Bounded t)
    (src : ReaderLeaves.Keys) (w padded : Usize) (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024)
    (v : FlatProtocol.Level) (member : v ∈ levels (shape k)) (qs : List Nat)
    (order : ReaderLeaves.keys src.val = MerkleFrontier.positions qs)
    (count : w.val = v.words) (pad : padded.val = width v) :
    RustNonce.transcript.Transcript.merkle_leaves t src w padded ⦃ out =>
      let fetched := (MerkleFrontier.fetch (back (8*v.words))
        (MerkleFrontier.positions qs)).run (bytes t.proof)
      ReaderLeaves.Exit t v.words (width v) (!v.final && v.folds == 6) qs out ∧
      match out.1 with
      | .Err _ => fetched = none
      | .Ok native => ∃ rows, fetched = some (rows,bytes out.2.proof) ∧
          (ReaderLeaves.table native).map ReaderLeaves.imageOf =
            rows.map (MerkleFrontier.leafHash v.words (width v)) ⦄ := by
  apply spec_mono (ReaderLeaves.supported t bound src w padded k lo hi v member qs order count pad)
  intro out h
  rw [pad] at h
  refine ⟨h,?_⟩
  obtain ⟨_,_,_,result⟩ := h.1
  cases status : out.1 with
  | Err e =>
    rw [status] at result
    exact result.2.1
  | Ok native =>
    rw [status] at result
    obtain ⟨_,rows,read,_,_,eq⟩ := result
    refine ⟨rows,read,?_⟩
    rw [eq,List.nil_append,List.map_map]
    rfl

open Aeneas Aeneas.Std WP RustPilot in
theorem capture_level (t : ReaderNonce.T) (bound : ReaderTranscript.Bounded t)
    (src : Slice ReaderMerkle.Entry) (room : 2*src.val.length ≤ Usize.max) :
    RustNonce.transcript.Transcript.merkle_level t src ⦃ out =>
      ReaderMerkle.Pulled t []
        (((MerkleFrontier.scan (ReaderMerkle.nodes src.val)).mapM
          (MerkleFrontier.fill (back 32))).run (bytes t.proof)) (ReaderMerkle.output out) ⦄ :=
  ReaderMerkle.level_pull t bound src room

def extract (v : FlatProtocol.Level) (qs : List Nat) : Pull (List MerkleFrontier.Path) := do
  let rows ← MerkleFrontier.fetch (back (8*v.words)) (MerkleFrontier.positions qs)
  let (_,history) ← MerkleFrontier.visit (back 32) MerkleFrontier.parentHash v.depth
    (rows.map (MerkleFrontier.leafHash v.words (width v)))
  pure (MerkleFrontier.paths v.words (width v) rows history qs)

def saved : List Event → Pull (List (List MerkleFrontier.Path))
  | [] => pure []
  | .opening v qs rows :: es => do
    let ps ← extract v qs
    guard (MerkleFrontier.event v (width v) ps = .opening v qs rows)
    let rest ← saved es
    pure (ps :: rest)
  | _ :: es => saved es

def capture : Capture := fun tail es => do
  let (openings,remaining) ← (saved es).run tail
  guard (remaining.length == (es.map consumed).sum)
  return ⟨es.flatMap wordsOf,openings⟩

def metadata : Event → List (List Nat)
  | .opening _ qs _ => [qs]
  | _ => []

theorem saved_order (es : List Event) (tail : Bytes) (os : List (List MerkleFrontier.Path))
    (left : Bytes) (seen : (saved es).run tail = some (os,left)) :
    os.map (List.map MerkleFrontier.Path.leafIndex) = es.flatMap metadata := by
  induction es generalizing tail os left with
  | nil => simp [saved] at seen; simp [seen.1.symm]
  | cons e es ih =>
    cases e <;> try exact ih tail os left seen
    case opening v qs rows =>
      cases h : (extract v qs).run tail with
      | none => simp [saved,h] at seen
      | some pair =>
        obtain ⟨ps,more⟩ := pair
        by_cases ok : MerkleFrontier.event v (width v) ps = .opening v qs rows
        · have indices := (Event.opening.inj ok).2.1
          cases next : (saved es).run more with
          | none => simp [saved,h,guard,ok,next] at seen
          | some result =>
            obtain ⟨rest,final⟩ := result
            simp [saved,h,guard,ok,next] at seen
            rw [← seen.1]
            simp only [List.map_cons,indices,ih _ _ _ next,List.flatMap_cons,metadata]
            rfl
        · have stopped : (failure : Pull Unit).run more = none := rfl
          simp [saved,h,guard,ok,stopped] at seen

theorem observed {tail : Bytes} {r : Read} {es : List Event}
    (h : represents capture tail r es) :
    r.scalars.val.map ReaderNonce.scalar = es.flatMap wordsOf ∧
      (view r).openings.map (List.map MerkleFrontier.Path.leafIndex) = es.flatMap metadata := by
  unfold represents capture at h
  cases s : (saved es).run tail with
  | none => simp [s] at h
  | some result =>
    obtain ⟨os,left⟩ := result
    simp only [s,Option.bind_eq_bind,Option.bind,guard] at h
    by_cases full : left.length = (es.map consumed).sum
    · simp [full] at h
      have eq := h
      rw [← eq]
      exact ⟨(congrArg Contents.scalars eq).symm, saved_order es tail os left s⟩
    · simp [full] at h

theorem bound (p : Passes) (h : Corresponds p capture) (c : FlatContract.Config)
    (r : FlatContract.Request) :
    run (kernel p) c r = reference c r := agreement h c r

end Compact.Portable.ReadStore
