module

public import MetalProgram

/-! Single-block BLAKE3 compression on sixteen 32-bit words. -/

@[expose] public section
namespace MetalChain
open Blake3Chunk

def evalOp (k : Call) (x y : Word) (v : Words) : Op → Words
  | .add i j arg =>
    let sum := v[k.index i] + v[k.index j]
    v.set (k.index i) (match arg with
      | .x => sum + x
      | .y => sum + y
      | .none => sum)
  | .rotate i j n =>
    v.set (k.index i) ((v[k.index i] ^^^ v[k.index j]).rotateLeft n)

def mix (v : Words) (k : Call) (x y : Word) : Words :=
  shader.mix.foldl (evalOp k x y) v

private theorem left_eq_right (x : Word) (k : Nat) (p : 0 < k) (q : k < 32) :
    x.rotateLeft k = x.rotateRight (32 - k) := by
  rw [BitVec.rotateLeft_eq_rotateLeftAux_of_lt q,
      BitVec.rotateRight_eq_rotateRightAux_of_lt (by omega)]
  unfold BitVec.rotateLeftAux BitVec.rotateRightAux
  rw [show 32 - (32 - k) = k from by omega, BitVec.or_comm]

set_option maxHeartbeats 1000000 in
/-- The eight in-place writes agree on all sixteen words, including the
twelve untouched registers. Each invocation must address four distinct words. -/
theorem mix_eq (v : Words) (k : Call) (x y : Word) :
    mix v k x y = g v k.a k.b k.c k.d x y := by
  obtain ⟨a, b, c, d, _, _, ab, ac, ad, bc, bd, cd⟩ := k
  have ab' : a.val ≠ b.val := fun h => ab (Fin.ext h)
  have ac' : a.val ≠ c.val := fun h => ac (Fin.ext h)
  have ad' : a.val ≠ d.val := fun h => ad (Fin.ext h)
  have bc' : b.val ≠ c.val := fun h => bc (Fin.ext h)
  have bd' : b.val ≠ d.val := fun h => bd (Fin.ext h)
  have cd' : c.val ≠ d.val := fun h => cd (Fin.ext h)
  simp only [mix, shader, List.foldl_cons, List.foldl_nil, evalOp,
    Call.index, g, Fin.getElem_fin, Vector.getElem_set,
    ite_true, ite_false, ab', ac', ad', bc', bd', cd',
    Ne.symm ab', Ne.symm ac', Ne.symm ad', Ne.symm bc', Ne.symm bd', Ne.symm cd',
    left_eq_right _ 16 (by decide) (by decide), left_eq_right _ 20 (by decide) (by decide),
    left_eq_right _ 24 (by decide) (by decide), left_eq_right _ 25 (by decide) (by decide)]
  apply Vector.ext
  intro j hj
  simp only [Vector.getElem_set]
  repeat' first | rfl | omega | split

/-- Gathering with the numbered row implements the shader's indexed loads. -/
def select (m : Words) (s : Row) : Words :=
  #v[m[s[0]], m[s[1]], m[s[2]], m[s[3]], m[s[4]], m[s[5]], m[s[6]], m[s[7]],
     m[s[8]], m[s[9]], m[s[10]], m[s[11]], m[s[12]], m[s[13]], m[s[14]], m[s[15]]]

def runRound (v m : Words) : Words :=
  shader.calls.foldl (fun state k => mix state k m[k.x] m[k.y]) v

theorem round_eq (v m : Words) : runRound v m = Blake3Chunk.round v m := by
  simp only [runRound, shader, List.foldl_cons, List.foldl_nil, mix_eq]
  rfl

private theorem first_row (m : Words) : select m shader.schedule[0] = m := by
  apply Vector.ext
  intro i hi
  have positions : i = 0 ∨ i = 1 ∨ i = 2 ∨ i = 3 ∨ i = 4 ∨ i = 5 ∨ i = 6 ∨ i = 7 ∨
      i = 8 ∨ i = 9 ∨ i = 10 ∨ i = 11 ∨ i = 12 ∨ i = 13 ∨ i = 14 ∨ i = 15 := by omega
  rcases positions with h | h | h | h | h | h | h | h |
      h | h | h | h | h | h | h | h <;> subst i <;> rfl

private theorem schedule_step (m : Words) (k : Nat) (h : k < 6) :
    select m shader.schedule[k + 1] = permute (select m shader.schedule[k]) := by
  have cases : k = 0 ∨ k = 1 ∨ k = 2 ∨ k = 3 ∨ k = 4 ∨ k = 5 := by omega
  rcases cases with h | h | h | h | h | h <;> subst k <;> rfl

def runRounds (v m : Words) : Words :=
  shader.schedule.toList.foldl (fun state s => runRound state (select m s)) v

set_option maxRecDepth 2048 in
theorem rounds_eq (v m : Words) : runRounds v m = rounds 7 v m := by
  have rows : shader.schedule.toList =
      [shader.schedule[0], shader.schedule[1], shader.schedule[2], shader.schedule[3],
       shader.schedule[4], shader.schedule[5], shader.schedule[6]] := by rfl
  simp only [runRounds, rows, List.foldl_cons, List.foldl_nil, round_eq]
  rw [schedule_step _ 5 (by decide), schedule_step _ 4 (by decide),
      schedule_step _ 3 (by decide), schedule_step _ 2 (by decide),
      schedule_step _ 1 (by decide), schedule_step _ 0 (by decide), first_row]
  rfl

def initialState (cv : CV) (flags : Word) : Words :=
  #v[cv[0], cv[1], cv[2], cv[3], cv[4], cv[5], cv[6], cv[7],
     shader.initial[0], shader.initial[1], shader.initial[2], shader.initial[3],
     0, 0, 64, flags]

def runCompress (cv : CV) (m : Words) (flags : Word) : CV :=
  let v := runRounds (initialState cv flags) m
  Vector.ofFn fun i => v[i.val] ^^^ v[i.val + 8]

/-- All input words and flags are arbitrary. Only the counter and block
size are specialised to the production single-chunk path. -/
theorem compress_eq (cv : CV) (m : Words) (flags : Word) :
    runCompress cv m flags = Blake3Chunk.compress cv m 0 0 64 flags := by
  unfold runCompress
  rw [rounds_eq]
  rfl

end MetalChain
