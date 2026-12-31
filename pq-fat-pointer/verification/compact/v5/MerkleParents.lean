module
import all Init.Control.State
import all Init.Control.Option
public import MerkleWindow

/-! Use the actual saved pairs to evaluate the independent parent layer.
    The reduction below keeps the parent hash call explicit. -/
@[expose] public section
namespace Compact.Portable.ReaderMerkle
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol RustNonce ReaderNonce ReaderTranscript MerkleFrontier
set_option maxHeartbeats 1200000

/-- Model the native two-at-a-time parent computation. A translated
    level always has even length, so no singleton is discarded. -/
def reducePairs (hash : Bytes → Bytes) : List Node → List Node
  | (index,left) :: (_,right) :: xs => (index/2,hash (left ++ right)) :: reducePairs hash xs
  | _ => []

theorem reduced (hash : Bytes → Bytes) (ps : List Branch) :
    reducePairs hash (ps.flatMap entries) = ps.map (compress hash) ∧
    (ps.flatMap entries).length = 2*ps.length := by
  induction ps with
  | nil => exact ⟨rfl,rfl⟩
  | cons p ps ih =>
    rw [List.flatMap_cons]
    constructor
    · simp only [entries,List.cons_append,List.nil_append,reducePairs,List.map_cons,
        show 2*p.index / 2 = p.index by omega]
      exact congrArg (List.cons (compress hash p)) ih.1
    · rw [List.length_append,ih.2,List.length_cons]
      simp [entries]
      omega

theorem parent_model (xs : List Node) (order : Sorted xs) :
    FlatProtocol.parents xs = (do
      let ps ← readPairs (scan xs)
      pure (ps.map (compress parentHash))) := by
  change MerkleFrontier.reference (takeBack 32) parentHash xs xs.zipIdx none [] = _
  rw [reference_eq,indexed_exact xs order]
  simp [readPairs]

theorem supplied_pairs (rs : List Request) (c d : Cursor) (ps : List Branch)
    (run : (readPairs rs).run c = some (ps,d)) : List.Forall₂ Fills rs ps := by
  induction rs generalizing c ps with
  | nil =>
    simp [readPairs] at run
    rw [run.1]
    exact .nil
  | cons r rs ih =>
    cases h : r.peer with
    | some b =>
      rw [known_read _ _ _ _ h] at run
      cases tail : (readPairs rs).run c with
      | none => simp [prepend,tail] at run
      | some z =>
        obtain ⟨xs,s⟩ := z
        simp [prepend,tail] at run
        obtain ⟨hps,hs⟩ := run
        subst ps
        subst s
        exact .cons ⟨b,.inr h,rfl⟩ (ih _ _ tail)
    | none =>
      rw [missing_read _ _ _ h] at run
      cases first : (takeBack 32).run c with
      | none => simp [first] at run
      | some value =>
        obtain ⟨b,u⟩ := value
        cases tail : (readPairs rs).run u with
        | none => simp [first,prepend,tail] at run
        | some z =>
          obtain ⟨xs,s⟩ := z
          simp [first,prepend,tail] at run
          obtain ⟨hps,hs⟩ := run
          subst ps
          subst s
          exact .cons ⟨b,.inl h,rfl⟩ (ih _ _ tail)

def ParentExit (t : T) (c : Cursor) (xs : List Node) (out : Reply Table) : Prop :=
  let n := needed (scan xs)
  match out.1 with
  | .Err e => e = .ProofExhausted ∧ c.back.length < n ∧
      (FlatProtocol.parents xs).run c = none ∧ Progress t c (32*(c.back.length/32)) out.2
  | .Ok table =>
      let level := nodes table.val
      n ≤ c.back.length ∧ table.val.length = 2*(scan xs).length ∧
      Sorted level ∧
      (∀ i ∈ indices xs, i ∈ indices level ∧ i ^^^ 1 ∈ indices level) ∧
      (∃ ps, List.Forall₂ Fills (scan xs) ps ∧ level = ps.flatMap entries) ∧
      (FlatProtocol.parents xs).run c = some (reducePairs parentHash level,afterBack c n) ∧
      Progress t c n out.2

/-- The current sorted frontier plus the physical back budget suffices.
    No hash-library agreement, successful read or prior path history is
    assumed. Parent images are evaluated using the independent hash. -/
theorem parents (t : T) (c : Cursor) (w : Window t c) (bound : Bounded t)
    (src : Slice Entry) (room : 2*src.val.length ≤ Usize.max)
    (order : Sorted (nodes src.val)) (budget : Budget c (scan (nodes src.val))) :
    transcript.Transcript.merkle_level t src ⦃ out =>
      ParentExit t c (nodes src.val) out ⦄ := by
  apply spec_mono (level_window t c w bound src room budget)
  rintro ⟨table | e,u⟩ h
  · obtain ⟨fits,ps,eq,read,progress⟩ := h
    have same : nodes table.val = ps.flatMap entries := eq
    have filled := supplied_pairs _ _ _ _ read
    obtain ⟨strict,all⟩ := stored _ ps order (filled_keys filled)
    obtain ⟨images,size⟩ := reduced parentHash ps
    refine ⟨fits,?_,?_,?_,⟨ps,filled,same⟩,?_,progress⟩
    · have len := congrArg List.length same
      rw [nodes,List.length_map,size,← filled.length_eq] at len
      exact len
    · rw [same]; exact strict
    · rw [same]; exact all
    · rw [parent_model _ order,same,images,StateT.run_bind,read]
      rfl
  · obtain ⟨error,short,stop,progress⟩ := h
    refine ⟨error,short,?_,progress⟩
    rw [parent_model _ order,StateT.run_bind,stop]
    rfl

/-- Every saved pair has 64 bytes, of which the supplied nodes
    account for 32 bytes apiece. This counts only digests. -/
theorem digest_accounting (xs : List Node) :
    needed (scan xs) + 32*xs.length = 64*(scan xs).length := by
  match xs with
  | [] => simp [scan,needed]
  | [(i,x)] => simp [scan,needed]
  | (i,x) :: (j,y) :: rest =>
    rw [scan]
    split
    · have ih := digest_accounting rest
      simp only [needed,Option.isSome_some,ite_true,List.length_cons]
      omega
    · have ih := digest_accounting ((j,y)::rest)
      simp only [needed,Option.isSome_none,Bool.false_eq_true,ite_false,List.length_cons] at *
      omega
termination_by xs.length
decreasing_by all_goals simp

theorem needed_le (rs : List Request) : needed rs ≤ 32*rs.length := by
  induction rs with
  | nil => simp [needed]
  | cons r rs ih =>
    rw [needed,List.length_cons]
    split <;> omega

theorem budget_max (src : Slice Entry) :
    needed (scan (nodes src.val)) ≤ 32*src.val.length := by
  have full : Digests (nodes src.val) := by
    intro a h
    obtain ⟨e,_,rfl⟩ := List.mem_map.mp h
    simp [node]
  have len := (scan_size _ full).1
  have size : (nodes src.val).length = src.val.length := List.length_map node
  exact (needed_le _).trans (Nat.mul_le_mul_left _ (len.trans size.le))

theorem supported_parents (t : T) (c : Cursor) (w : Window t c) (bound : Bounded t)
    (src : Slice Entry) (cap : src.val.length ≤ 226)
    (order : Sorted (nodes src.val)) (budget : Budget c (scan (nodes src.val))) :
    transcript.Transcript.merkle_level t src ⦃ out =>
      ParentExit t c (nodes src.val) out ⦄ := by
  have small : 452 ≤ Usize.max := by scalar_tac
  exact parents t c w bound src (by omega) order budget

end Compact.Portable.ReaderMerkle
