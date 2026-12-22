module
public import FlatTranspose.Bridge
@[expose] public section

namespace FlatTranspose
open ScalarBridge FlatProtocol
noncomputable section

def word (v : Store) (a : Nat) : Algebra.Word :=
  Array.ofFn (fun j : Fin 32 => scalar (v a j.val))

def memory (arr : Array Nat) (v : Store) : Prop :=
  ∀ i j, i < 372 → j < 32 → arr[32*i+j]?.getD 0 = scalar (v i j)

theorem word_bit (v : Store) (a j : Nat) (hj : j < 32) :
    (word v a)[j]?.getD 0 = scalar (v a j) := by
  simp [word, hj]

theorem mix_op (v : Store) (a b rot n : Nat)
    (h : ∀ j, v n j = out v j (.mix a b rot)) :
    Algebra.mix (word v a) (word v b) rot = word v n := by
  unfold Algebra.mix word
  apply congrArg Array.ofFn
  funext j
  simp only [h, out, s_add, Array.getElem?_ofFn, dite_eq_left (Nat.mod_lt _ (by decide : 0<32)),
    Option.getD_some]

abbrev Acc := Array Algebra.Gate × Nat × Algebra.Word

def bitStep (arr : Array Nat) (v : Store) (a b : Nat) (acc : Acc) (j : Nat) : Acc :=
  let prev := acc.2.1
  let c := arr[1152+acc.1.size]?.getD 0
  let x := (word v a)[j]?.getD 0 ^^^ prev
  let y := (word v b)[j]?.getD 0
  (acc.1.push (x,y ^^^ prev,prev ^^^ c),c,acc.2.2.push (x ^^^ y))

def emitted (v : Store) (a b num : Nat) (gs : Array Algebra.Gate) (k : Nat) : Array Algebra.Gate :=
  (gs.toList ++ (List.range k).map (fun j => readTriple (gateWord v a b num j))).toArray

def partialWord (v : Store) (n k : Nat) : Algebra.Word :=
  ((List.range k).map (fun j => scalar (v n j))).toArray

theorem partial_full (v : Store) (n : Nat) : partialWord v n 32 = word v n := by
  apply Array.ext
  · simp [partialWord, word]
  · intro i hi hj
    simp [partialWord, word]

theorem emit_succ (v : Store) (a b num k : Nat) (gs : Array Algebra.Gate) :
    emitted v a b num gs (k+1) =
      (emitted v a b num gs k).push (readTriple (gateWord v a b num k)) := by
  apply Array.ext'
  simp [emitted,List.range_succ]

theorem partial_succ (v : Store) (n k : Nat) :
    partialWord v n (k+1) = (partialWord v n k).push (scalar (v n k)) := by
  apply Array.ext'
  simp [partialWord,List.range_succ]

theorem bit_loop (arr : Array Nat) (v : Store) (a b num n k : Nat)
    (gs : Array Algebra.Gate) (hgs : gs.size = 32*num) (hm : memory arr v)
    (hn : num < 336) (h : ∀ j, v n j = out v j (.add a b num)) (hk : k ≤ 32) :
    (List.range k).foldl (bitStep arr v a b) (gs,0,#[]) =
      (emitted v a b num gs k, scalar (cin v (36+num) k), partialWord v n k) := by
  induction k with
  | zero => simp [emitted,cin,partialWord,s_zero]
  | succ k ih =>
    have hs : 1152+(emitted v a b num gs k).size = 32*(36+num)+k := by
      simp [emitted,hgs]; omega
    rw [List.range_succ, List.foldl_append, ih (by omega), List.foldl_cons, List.foldl_nil,
      bitStep, emit_succ, partial_succ]
    simp only [word_bit _ _ k (by omega), hs, hm (36+num) k (by omega) (by omega),
      readTriple, gateWord, h, out, s_add]
    simp only [cin, Nat.succ_pos, ite_true, Nat.add_sub_cancel]

theorem adder_op (arr : Array Nat) (v : Store) (a b num n : Nat)
    (gs : Array Algebra.Gate) (hgs : gs.size = 32*num) (hm : memory arr v)
    (hn : num < 336) (h : ∀ j, v n j = out v j (.add a b num)) :
    Algebra.adder arr (word v a) (word v b) gs =
      (word v n, emitted v a b num gs 32) := by
  simp only [Algebra.adder, Std.Legacy.Range.forIn_eq_forIn_range',
    List.forIn_pure_yield_eq_foldl, Id.run_pure, pure_bind]
  have hh := bit_loop arr v a b num n 32 gs hgs hm hn h le_rfl
  rw [List.range_eq_range', partial_full] at hh
  unfold bitStep at hh
  rw [show [:32].size = 32 by rfl, hh]

end
end FlatTranspose
