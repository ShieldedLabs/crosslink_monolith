module
public import NamedWorkerPlan

@[expose] public section
namespace RustSignature
open FlatSpec FlatProtocol
open Aeneas Aeneas.Std RustEval RustEval.Lookup Compact.Portable PlanCost RustCall
set_option maxHeartbeats 750000

/-- The mathematical finalizer name has the same four little-endian
    words as the Rust array. -/
def nameBytes (words : List Nat) : Bytes :=
  words.flatMap (littleEndian 8)

theorem nameBytes_length (words : List Nat) : (nameBytes words).length = 8*words.length := by
  induction words with
  | nil => rfl
  | cons w ws ih =>
    simp only [nameBytes,List.flatMap_cons,List.length_append,littleEndian_length,List.length_cons]
    change 8 + (nameBytes ws).length = 8 * (ws.length + 1)
    rw [ih]
    omega

private theorem dropWord (w : Nat) (ws : List Nat) (i : Nat) :
    (nameBytes (w::ws)).drop (8 * (i+1)) = (nameBytes ws).drop (8*i) := by
  simp only [nameBytes,List.flatMap_cons,List.drop_append]
  have len : (littleEndian 8 w).length ≤ 8 * (i + 1) := by
    rw [littleEndian_length]; omega
  rw [List.drop_eq_nil_of_le len,List.nil_append,littleEndian_length]
  congr 1

theorem readWord (words : List Nat) (fits : ∀ w ∈ words, w < 2^64)
    (i : Nat) (h : i < words.length) :
    low 8 ((nameBytes words).drop (8*i)) = words[i] := by
  induction words generalizing i with
  | nil => simp at h
  | cons w ws ih =>
    cases i with
    | zero =>
      have bound := fits w (by simp)
      simp only [Nat.mul_zero,List.drop_zero,nameBytes,List.flatMap_cons,low,
        List.take_append_of_le_length (show 8 ≤ (littleEndian 8 w).length by simp),
        List.getElem_cons_zero]
      have same : (littleEndian 8 w).take 8 = littleEndian 8 w := by
        nth_rw 1 [← littleEndian_length 8 w]
        exact List.take_length
      rw [same]
      exact littleEndian_read (n:=8) (x:=w) bound
    | succ i =>
      rw [dropWord,List.getElem_cons_succ]
      exact ih (fun u hu => fits u (by simp [hu])) i (by simpa using h)

theorem wordsName (words : List Nat) (fits : ∀ w ∈ words, w < 2^64) :
    DigestWindow.words words.length (nameBytes words) = words := by
  apply List.ext_getElem
  · simp [DigestWindow.words]
  · intro i hi₁ hi₂
    simp only [DigestWindow.words,List.getElem_ofFn]
    exact readWord words fits i hi₂

theorem selectedName (p : RustPaths.Path) (finalizer : Std.Array U64 4#usize) :
    selectedWords p (some finalizer) = DigestWindow.words 4 (nameBytes (PathWords.limbs finalizer)) := by
  have n : (PathWords.limbs finalizer).length = 4 := by simp [PathWords.limbs]
  have bound : ∀ w ∈ PathWords.limbs finalizer, w < 2^64 := by
    intro w h
    obtain ⟨x,_,rfl⟩ := List.mem_map.mp h
    scalar_tac
  simpa only [selectedWords,n] using (wordsName (PathWords.limbs finalizer) bound).symm

theorem selectedNameLength (finalizer : Std.Array U64 4#usize) :
    (nameBytes (PathWords.limbs finalizer)).length = 32 := by
  simp [nameBytes_length,PathWords.limbs]

end RustSignature

@[expose] public section
namespace RustSignature
open FlatSpec FlatProtocol
open Aeneas Aeneas.Std RustEval RustEval.Lookup Compact.Portable PlanCost RustCall
set_option maxHeartbeats 750000

theorem limb_bound {n : Usize} (words : Std.Array U64 n) :
    ∀ w ∈ PathWords.limbs words, w < 2^64 := by
  intro w h
  obtain ⟨x,_,rfl⟩ := List.mem_map.mp h
  scalar_tac

theorem keyWords_bytes (p : RustPaths.Path) :
    PathWords.keyWords (nameBytes (PathWords.limbs p.pk)) = PathWords.limbs p.pk := by
  have len : (PathWords.limbs p.pk).length = 6 := by simp [PathWords.limbs]
  calc
    _ = DigestWindow.words 6 (nameBytes (PathWords.limbs p.pk)) := by
      simp only [DigestWindow.words,List.ofFn_succ,List.ofFn_zero]
      rfl
    _ = _ := by
      have h := wordsName _ (limb_bound p.pk)
      simpa only [len] using h

def hintWords (p : RustPaths.Path) : List Nat :=
  PathWords.limbs p.digest ++ (p.messages.val.map PathWords.limbs).flatten

theorem hint_bound (p : RustPaths.Path) : ∀ w ∈ hintWords p, w < 2^64 := by
  intro w h
  rcases List.mem_append.mp h with h | h
  · exact limb_bound p.digest w h
  · obtain ⟨a,ha,hw⟩ := List.mem_flatten.mp h
    obtain ⟨x,_,rfl⟩ := List.mem_map.mp ha
    exact limb_bound x w hw

theorem hint_split (p : RustPaths.Path) :
    (hintWords p).take 4 = PathWords.limbs p.digest ∧
    (hintWords p).drop 4 = (p.messages.val.map PathWords.limbs).flatten := by
  have len : (PathWords.limbs p.digest).length = 4 := by simp [PathWords.limbs]
  simp only [hintWords,← len,List.take_left,List.drop_left, and_self]

theorem message_lengths (p : RustPaths.Path) :
    (p.messages.val.map PathWords.limbs).length = 3 ∧
    ∀ r ∈ p.messages.val.map PathWords.limbs, r.length = 2 := by
  constructor
  · simp
  · intro r h
    obtain ⟨_,_,rfl⟩ := List.mem_map.mp h
    simp [PathWords.limbs]

theorem hintroundtrip (p : RustPaths.Path) :
    PathWords.digestWords (nameBytes (hintWords p)) = PathWords.limbs p.digest ∧
    PathWords.messageWords (nameBytes (hintWords p)) = p.messages.val.map PathWords.limbs := by
  have hd : (PathWords.limbs p.digest).length = 4 := by simp [PathWords.limbs]
  have ⟨hl,hw⟩ := message_lengths p
  generalize hmsg : p.messages.val.map PathWords.limbs = messages at hl hw ⊢
  have splitMsg : ∃ a b c, messages = [a,b,c] := by
    match messages with
    | [a,b,c] => exact ⟨a,b,c,rfl⟩
    | [] | [_] | [_,_] | _::_::_::_::_ => simp at hl
  obtain ⟨a,b,c,rfl⟩ := splitMsg
  have la := hw a (by simp)
  have lb := hw b (by simp)
  have lc := hw c (by simp)
  have expanded : hintWords p = PathWords.limbs p.digest ++ a ++ b ++ c := by
    simp [hintWords,hmsg,List.append_assoc]
  have cnt : (hintWords p).length = 10 := by simp [expanded,hd,la,lb,lc]
  have eq : DigestWindow.words 10 (nameBytes (hintWords p)) = hintWords p := by
    rw [← cnt,wordsName _ (hint_bound p)]
  have front : PathWords.digestWords (nameBytes (hintWords p)) =
      (DigestWindow.words 10 (nameBytes (hintWords p))).take 4 := by
    simp only [PathWords.digestWords,DigestWindow.words,List.ofFn_succ,List.ofFn_zero]
    rfl
  rw [front,eq,(hint_split p).1]
  constructor
  · rfl
  · have pair (xs : List Nat) (h : xs.length = 2) : ∃ x y, xs = [x,y] := by
      match xs with
      | [x,y] => exact ⟨x,y,rfl⟩
      | [] | [_] | _::_::_::_ => simp at h
    obtain ⟨x₀,x₁,rfl⟩ := pair a la
    obtain ⟨x₂,x₃,rfl⟩ := pair b lb
    obtain ⟨x₄,x₅,rfl⟩ := pair c lc
    have last := congrArg (List.drop 4) eq
    rw [(hint_split p).2,hmsg] at last
    simp only [DigestWindow.words,List.ofFn_succ,List.ofFn_zero,List.drop_succ_cons,List.drop_zero,
      List.flatten_cons,List.flatten_nil,List.cons_append,List.nil_append] at last
    let regroup (xs : List Nat) : List (List Nat) :=
      [xs.take 2,(xs.drop 2).take 2,xs.drop 4]
    have grouped := congrArg regroup last
    dsimp only [regroup] at grouped
    simpa only [PathWords.messageWords,List.take_succ_cons,List.take_zero,List.drop_succ_cons,
      List.drop_zero,Fin.val_succ,Fin.val_zero,Nat.reduceAdd,Nat.reduceMul] using grouped

/-- The fixed-size Rust inputs satisfy the plan's byte representation law. -/
theorem pathValid (p : RustPaths.Path) : WordDigits.Valid p := by
  have h := hintroundtrip p
  change PathVector.project p =
    PathReader.decode (nameBytes (PathWords.limbs p.pk)) (nameBytes (hintWords p))
  simp only [PathReader.decode,keyWords_bytes,h.1,h.2]
  rfl


theorem named_schedule (b : State) (p : RustPaths.Path) (finalizer : Std.Array U64 4#usize)
    (id : Bytes) (key : b.key = NativePlan.keyOf id) (start : b.next = 0#usize)
    {r e : RustEval.Row → ScalarBridge.E} {xs : Tape}
    (record : Recorded r e xs b.sink) :
    ∃ out : State, ∃ commands,
      namedRoot eval b (namedProject p (some finalizer)) = Aeneas.Std.Result.ok out ∧
      out.next.val = 561 ∧ out.key = NativePlan.keyOf (WordDigits.recovered p).1 ∧
      run b.sink commands = Aeneas.Std.Result.ok out.sink ∧
      Recorded r e (commands.foldl emit xs) out.sink ∧
      (specNamed id (WordDigits.recovered p).1 (WordDigits.recovered p).2
        (nameBytes (PathWords.limbs finalizer)) 4).run (planned b.next xs) =
        ((),planned out.next (commands.foldl emit xs)) :=
  exact_schedule b p (some finalizer) (pathValid p) id _ 4 (by decide)
    (selectedName p finalizer) key start record

end RustSignature
