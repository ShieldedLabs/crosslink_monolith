module
public import FlatTranspose.Rounds
@[expose] public section
namespace FlatTranspose
open ScalarBridge FlatProtocol
noncomputable section

theorem push_all (gs : Array Algebra.Gate) (xs : List Nat) :
    (xs.foldl (fun g z => g.push (0,0,z)) gs).toList =
      gs.toList ++ xs.map (fun z => (0,0,z)) := by
  induction xs generalizing gs with
  | nil => simp
  | cons _ _ _ => simp

theorem final_word (v : Store) (i : Nat) :
    (Algebra.mix (Algebra.mix (word v (state i)) (word v (state (i+8))) 0)
      (word v (28+i)) 0).toList.map (fun z => (0,0,z)) =
      ((List.range 32).map (finalGate state v i)).map readTriple := by
  apply List.ext_getElem
  · simp [Algebra.mix]
  · intro j hj hk
    have h : j<32 := by simpa using hk
    simp only [List.getElem_map, Array.getElem_toList, List.getElem_range, Algebra.mix,
      Array.getElem_ofFn, Array.getElem?_ofFn, Nat.add_zero, Nat.mod_eq_of_lt h,
      dite_eq_left h, Option.getD_some, word_bit _ _ _ h, readTriple, finalGate,s_add,s_zero]

theorem state_word (v : Store) (i : Nat) (hi : i < 16) :
    (completed.2.s.map (word v))[i]?.getD #[] = word v (state i) := by
  rw [sl_map _ _ _ (by rw [schedule_cert.2.2.1]; exact hi), schedule_cert.2.2.2 ⟨i,hi⟩]

theorem emit_exact (arr : Array Nat) (v : Store) (hm : memory arr v)
    (gs : Array Algebra.Gate) (i : Nat) (hi : i < 8) :
    (emitWord arr (completed.2.s.map (word v)) gs i).toList =
      gs.toList ++ ((List.range 32).map (finalGate state v i)).map readTriple := by
  rw [emitWord, state_word v i (by omega), state_word v (i+8) (by omega),
    raw_word _ _ hm _ (by omega), ← Array.foldl_toList, push_all, final_word]

theorem emit_loop (arr : Array Nat) (v : Store) (hm : memory arr v)
    (gs : Array Algebra.Gate) (k : Nat) (hk : k ≤ 8) :
    ((List.range k).foldl (emitWord arr (completed.2.s.map (word v))) gs).toList =
      gs.toList ++ (outputList state v k).map readTriple := by
  induction k with
  | zero => simp [outputList]
  | succ k ih =>
    rw [List.range_succ, List.foldl_append, List.foldl_cons, List.foldl_nil, emit_exact _ _ hm _ _ (by omega),
      ih (by omega)]
    simp [outputList,List.range_succ]

theorem forward_exact (arr : Array Nat) (row : Nat → E) (active : E) (hr : Reads arr row) :
    ForwardAgrees arr row active := by
  have h := rounds_agree arr row active hr
  dsimp only at h
  rw [ForwardAgrees, eval_exact, eval]
  rw [h.1, emit_loop _ _ (values_read arr row active hr) _ 8 le_rfl, h.2, wireList, List.map_append]
  rfl

theorem reads_dense (row : Nat → E) : Reads (dense row) row := by
  intro i hi
  simp [dense,show i<16384 by omega]

theorem exact_bias (rho beta : E) (p mem : List E) (hp : p.length = 14) :
    Algebra.gateMap (scalar rho) (p.map scalar) (mem.map scalar) (scalar beta) #[] 1 =
      scalar (wiring (basis p) (basis mem) rho beta).2 := by
  apply algebra_bias rho beta p mem hp
  apply forward_exact
  intro i _
  rw [s_zero]; simp

theorem exact_check (rho beta : E) (p mem point slices : List E) (hp : p.length = 14)
    (hs : slices.length = 64) :
    Algebra.gateMap (scalar rho) (p.map scalar) (mem.map scalar) (scalar beta)
      (protocolRow point slices) 0 =
    scalar (checkValue (wiring (basis p) (basis mem) rho beta).1
      (basis point) (readSlice slices)) := by
  apply protocol_check rho beta p mem point slices hp hs
  apply forward_exact
  rw [point_row _ _ hs]
  exact reads_dense _

end
end FlatTranspose
