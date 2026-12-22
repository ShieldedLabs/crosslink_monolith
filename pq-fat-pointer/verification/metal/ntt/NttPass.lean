import NttSchedule

/-!
# A whole pass against the reference layers, word by word
-/

namespace MetalNtt

theorem rows_of_word (S w : Nat) : w = (w / S) * S + w % S := by
  rw [Nat.mul_comm]; exact (Nat.div_add_mod w S).symm

theorem layer_rows (tw : Nat → W) (S d : Nat) (hd : 0 < d) (buf : Nat → W) (o : Nat) (ho : o < S) :
    (fun q => refLayer tw (d * S) buf (q * S + o)) = slab tw d (fun q => buf (q * S + o)) :=
  funext fun Q => refLayer_rows tw S d hd buf Q o ho

/-- `ntt_pass3` computes layers `layer`, `layer + 1`, `layer + 2` when the stride `S` is
the half block of the last of them: `4*S`, `2*S` and `S` words per half. `T l b` is the
twiddle of block `b` at layer `l`. -/
theorem pass3_eq (T : Nat → Nat → W) (layer S : Nat) (hS : 0 < S) (buf : Nat → W) (w : Nat) :
    pass3 T layer S buf w =
      refLayer (T (layer + 2)) (1 * S)
        (refLayer (T (layer + 1)) (2 * S) (refLayer (T layer) (4 * S) buf)) w := by
  have ho : w % S < S := Nat.mod_lt w hS
  generalize hQ : w / S = Q
  generalize hO : w % S = o at ho
  have hw : w = Q * S + o := by rw [← hQ, ← hO]; exact rows_of_word S w
  have blk : w / (8 * S) = Q / 8 := by rw [hw]; exact (split S 8 Q o (by omega) ho).1
  rw [show (refLayer (T (layer + 2)) (1 * S)
      (refLayer (T (layer + 1)) (2 * S) (refLayer (T layer) (4 * S) buf)) w) =
      (refLayer (T (layer + 2)) (1 * S)
      (refLayer (T (layer + 1)) (2 * S) (refLayer (T layer) (4 * S) buf)) (Q * S + o)) by rw [hw]]
  rw [refLayer_rows _ S 1 (by omega) _ Q o ho, layer_rows _ S 2 (by omega) _ o ho,
    layer_rows _ S 4 (by omega) _ o ho]
  generalize hg : (fun q => buf (q * S + o)) = g
  have hq : Q % 8 < 8 := Nat.mod_lt Q (by omega)
  have eQ : Q = 8 * (Q / 8) + Q % 8 := (Nat.div_add_mod Q 8).symm
  generalize hB : Q / 8 = B at eQ blk
  generalize hr : Q % 8 = q at eQ hq
  have lhs : pass3 T layer S buf w = bf8 (group g 8 B) (slot T layer B) q := by
    unfold pass3 kernelPass
    simp only [blk, hQ, hO, hr]
    congr 1
    funext i
    unfold group
    rw [← hg]
    have : B * (S * 8) + o + i * S = (8 * B + i) * S + o := by
      rw [Nat.add_mul, Nat.mul_comm S 8, ← Nat.mul_assoc, Nat.mul_comm B 8]; omega
    rw [this]
  rw [lhs, bf8_layers _ _ q hq, eQ, slab_group _ 1 8 4 (by omega) (by omega)]
  apply slab_congr _ _ 1 8 _ _ q hq (by omega)
  · intro i hi
    unfold group
    rw [slab_group _ 2 8 2 (by omega) (by omega)]
    symm
    apply slab_congr _ _ 2 8 _ _ i hi (by omega)
    · intro j hj
      unfold group
      rw [slab_group _ 4 8 1 (by omega) (by omega)]
      symm
      apply slab_congr _ _ 4 8 _ _ j hj (by omega)
      · intro _ _; rfl
      · intro b hb
        have : b = 0 := by omega
        subst this
        simp [slot, depth, sub]
    · intro b hb
      have : b = 0 ∨ b = 1 := by omega
      rcases this with rfl | rfl <;> simp [slot, depth, sub, Nat.shiftLeft_eq] <;> congr 1 <;> omega
  · intro b hb
    have : b = 0 ∨ b = 1 ∨ b = 2 ∨ b = 3 := by omega
    rcases this with rfl | rfl | rfl | rfl <;>
      simp [slot, depth, sub, Nat.shiftLeft_eq] <;> congr 1 <;> omega

/-- `ntt_pass2` computes layers `layer` and `layer + 1`. -/
theorem pass2_eq (T : Nat → Nat → W) (layer S : Nat) (hS : 0 < S) (buf : Nat → W) (w : Nat) :
    pass2 T layer S buf w =
      refLayer (T (layer + 1)) (1 * S) (refLayer (T layer) (2 * S) buf) w := by
  have ho : w % S < S := Nat.mod_lt w hS
  generalize hQ : w / S = Q
  generalize hO : w % S = o at ho
  have hw : w = Q * S + o := by rw [← hQ, ← hO]; exact rows_of_word S w
  have blk : w / (4 * S) = Q / 4 := by rw [hw]; exact (split S 4 Q o (by omega) ho).1
  rw [show (refLayer (T (layer + 1)) (1 * S) (refLayer (T layer) (2 * S) buf) w) =
      (refLayer (T (layer + 1)) (1 * S) (refLayer (T layer) (2 * S) buf) (Q * S + o)) by rw [hw]]
  rw [refLayer_rows _ S 1 (by omega) _ Q o ho, layer_rows _ S 2 (by omega) _ o ho]
  generalize hg : (fun q => buf (q * S + o)) = g
  have hq : Q % 4 < 4 := Nat.mod_lt Q (by omega)
  have eQ : Q = 4 * (Q / 4) + Q % 4 := (Nat.div_add_mod Q 4).symm
  generalize hB : Q / 4 = B at eQ blk
  generalize hr : Q % 4 = q at eQ hq
  have lhs : pass2 T layer S buf w = bf4 (group g 4 B) (slot T layer B) q := by
    unfold pass2 kernelPass
    simp only [blk, hQ, hO, hr]
    congr 1
    funext i
    unfold group
    rw [← hg]
    have : B * (S * 4) + o + i * S = (4 * B + i) * S + o := by
      rw [Nat.add_mul, Nat.mul_comm S 4, ← Nat.mul_assoc, Nat.mul_comm B 4]; omega
    rw [this]
  rw [lhs, bf4_layers _ _ q hq, eQ, slab_group _ 1 4 2 (by omega) (by omega)]
  apply slab_congr _ _ 1 4 _ _ q hq (by omega)
  · intro i hi
    unfold group
    rw [slab_group _ 2 4 1 (by omega) (by omega)]
    symm
    apply slab_congr _ _ 2 4 _ _ i hi (by omega)
    · intro _ _; rfl
    · intro b hb
      have : b = 0 := by omega
      subst this
      simp [slot, depth, sub]
  · intro b hb
    have : b = 0 ∨ b = 1 := by omega
    rcases this with rfl | rfl <;> simp [slot, depth, sub, Nat.shiftLeft_eq] <;> congr 1 <;> omega

/-- `ntt_pass1` computes layer `layer`. -/
theorem pass1_eq (T : Nat → Nat → W) (layer S : Nat) (hS : 0 < S) (buf : Nat → W) (w : Nat) :
    pass1 T layer S buf w = refLayer (T layer) (1 * S) buf w := by
  have ho : w % S < S := Nat.mod_lt w hS
  generalize hQ : w / S = Q
  generalize hO : w % S = o at ho
  have hw : w = Q * S + o := by rw [← hQ, ← hO]; exact rows_of_word S w
  have blk : w / (2 * S) = Q / 2 := by rw [hw]; exact (split S 2 Q o (by omega) ho).1
  rw [show refLayer (T layer) (1 * S) buf w = refLayer (T layer) (1 * S) buf (Q * S + o) by rw [hw]]
  rw [refLayer_rows _ S 1 (by omega) _ Q o ho]
  generalize hg : (fun q => buf (q * S + o)) = g
  have hq : Q % 2 < 2 := Nat.mod_lt Q (by omega)
  have eQ : Q = 2 * (Q / 2) + Q % 2 := (Nat.div_add_mod Q 2).symm
  generalize hB : Q / 2 = B at eQ blk
  generalize hr : Q % 2 = q at eQ hq
  have lhs : pass1 T layer S buf w = bf2 (group g 2 B) (slot T layer B) q := by
    unfold pass1 kernelPass
    simp only [blk, hQ, hO, hr]
    congr 1
    funext i
    unfold group
    rw [← hg]
    have : B * (S * 2) + o + i * S = (2 * B + i) * S + o := by
      rw [Nat.add_mul, Nat.mul_comm S 2, ← Nat.mul_assoc, Nat.mul_comm B 2]; omega
    rw [this]
  rw [lhs, bf2_layers _ _ q hq, eQ, slab_group _ 1 2 1 (by omega) (by omega)]
  apply slab_congr _ _ 1 2 _ _ q hq (by omega)
  · intro _ _; rfl
  · intro b hb
    have : b = 0 := by omega
    subst this
    simp [slot, depth, sub]

end MetalNtt
