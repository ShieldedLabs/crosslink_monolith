import NttField

/-!
# One pass of `ntt_pass1/2/3` is one, two or three reference layers

The reference layer is the sweep of `reference::transform` in ntt.rs (and of
`AdditiveNttF64::forward_transform`): the top half `u` and bottom half `v` of every
block become `u ^ v*t` and `v ^ (u ^ v*t)`. The kernel's pass gives each thread a row
group of 2, 4 or 8 words one stride apart and runs the `NTT_BF` list on it. The
theorems say the two agree on every word of an infinite buffer; `NttGrid` says which
thread owns which word of the finite one.
-/

namespace MetalNtt

/-- One layer with `h` words per half block and twiddle `tw b` for block `b`. -/
def refLayer (tw : Nat → W) (h : Nat) (buf : Nat → W) : Nat → W := fun w =>
  let t := tw (w / (2 * h))
  if w % (2 * h) < h then buf w ^^^ mul (buf (w + h)) t
  else buf w ^^^ (buf (w - h) ^^^ mul (buf w) t)

/-- `NTT_BF(a, b, q)`: `x[a] ^= ntt_mul(x[b], T_q); x[b] ^= x[a];`. -/
def bf (x : Nat → W) (a b : Nat) (t : W) : Nat → W := fun i =>
  if i = a then x a ^^^ mul (x b) t
  else if i = b then x b ^^^ (x a ^^^ mul (x b) t)
  else x i

/-- The radix-2 list of `ntt_body<1>`. -/
def bf2 (x : Nat → W) (t : Nat → W) : Nat → W := bf x 0 1 (t 0)

/-- The radix-4 list of `ntt_body<2>`, in the kernel's order. -/
def bf4 (x : Nat → W) (t : Nat → W) : Nat → W :=
  bf (bf (bf (bf x 0 2 (t 0)) 1 3 (t 0)) 0 1 (t 1)) 2 3 (t 2)

/-- The radix-8 list of `ntt_body<3>`, in the kernel's order. -/
def bf8 (x : Nat → W) (t : Nat → W) : Nat → W :=
  let a := bf (bf (bf (bf x 0 4 (t 0)) 1 5 (t 0)) 2 6 (t 0)) 3 7 (t 0)
  let b := bf (bf (bf (bf a 0 2 (t 1)) 1 3 (t 1)) 4 6 (t 2)) 5 7 (t 2)
  bf (bf (bf (bf b 0 1 (t 3)) 2 3 (t 4)) 4 5 (t 5)) 6 7 (t 6)

/-- The twiddle a thread computes for table `q` of block `block` (ntt.metal lines 61-64):
`depth` and `sub` select layer `layer + depth` and block `(block << depth) + sub`. -/
def depth (q : Nat) : Nat := if q = 0 then 0 else if q < 3 then 1 else 2
def sub (q : Nat) : Nat := if q = 0 then 0 else if q < 3 then q - 1 else q - 3
def slot (T : Nat → Nat → W) (layer block : Nat) (q : Nat) : W :=
  T (layer + depth q) ((block <<< depth q) + sub q)

/-- A pass of `R = 2^layers` rows per group with stride `S` words: word `w` lies in
block `w / (R*S)`, at element `(w / S) % R` of the group whose first word is
`block * (S*R) + w % S`; element `q` is at `d[q * stride]`. -/
def kernelPass (R : Nat) (run : (Nat → W) → (Nat → W) → Nat → W)
    (T : Nat → Nat → W) (layer S : Nat) (buf : Nat → W) : Nat → W := fun w =>
  let block := w / (R * S)
  let first := block * (S * R) + w % S
  run (fun q => buf (first + q * S)) (slot T layer block) ((w / S) % R)

def pass1 := kernelPass 2 bf2
def pass2 := kernelPass 4 bf4
def pass3 := kernelPass 8 bf8

/-! ## Rows instead of words -/

/-- The same layer on whole rows of stride `S`: `d` rows per half block. -/
def slab (tw : Nat → W) (d : Nat) (g : Nat → W) : Nat → W := fun q =>
  let t := tw (q / (2 * d))
  if q % (2 * d) < d then g q ^^^ mul (g (q + d)) t
  else g q ^^^ (g (q - d) ^^^ mul (g q) t)

theorem split (S c Q o : Nat) (hc : 0 < c) (ho : o < S) :
    (Q * S + o) / (c * S) = Q / c ∧ (Q * S + o) % (c * S) = (Q % c) * S + o := by
  have hS : 0 < S := by omega
  have pos : 0 < c * S := Nat.mul_pos hc hS
  have e : Q * S + o = (c * S) * (Q / c) + ((Q % c) * S + o) := by
    have h : Q * S = (c * (Q / c) + Q % c) * S := by rw [Nat.div_add_mod]
    rw [h, Nat.add_mul, Nat.mul_right_comm, Nat.add_assoc]
  have lt : (Q % c) * S + o < c * S := by
    have m : Q % c + 1 ≤ c := Nat.mod_lt Q hc
    have := Nat.mul_le_mul_right S m
    rw [Nat.add_mul, Nat.one_mul] at this
    omega
  constructor
  · rw [e, Nat.mul_add_div pos, Nat.div_eq_of_lt lt, Nat.add_zero]
  · rw [e, Nat.mul_add_mod_self_left, Nat.mod_eq_of_lt lt]

/-- A layer of `d*S` words per half acts on the rows `Q*S + o` as `slab d`. -/
theorem refLayer_rows (tw : Nat → W) (S d : Nat) (hd : 0 < d) (buf : Nat → W)
    (Q o : Nat) (ho : o < S) :
    refLayer tw (d * S) buf (Q * S + o) = slab tw d (fun q => buf (q * S + o)) Q := by
  have hS : 0 < S := by omega
  obtain ⟨dv, md⟩ := split S (2 * d) Q o (by omega) ho
  have two : 2 * (d * S) = 2 * d * S := by rw [Nat.mul_assoc]
  unfold refLayer slab
  simp only [two, dv, md]
  have cond : (Q % (2 * d) * S + o < d * S) ↔ Q % (2 * d) < d := by
    constructor
    · intro h
      apply Decidable.byContradiction
      intro n
      have := Nat.mul_le_mul_right S (Nat.le_of_not_lt n)
      omega
    · intro h
      have := Nat.mul_le_mul_right S (show Q % (2 * d) + 1 ≤ d from h)
      rw [Nat.add_mul, Nat.one_mul] at this
      omega
  by_cases c : Q % (2 * d) < d
  · rw [takeThen (cond.mpr c), takeThen c]
    have : Q * S + o + d * S = (Q + d) * S + o := by rw [Nat.add_mul]; omega
    rw [this]
  · rw [takeElse (fun h => c (cond.mp h)), takeElse c]
    have ge : d ≤ Q := by
      have := Nat.mod_le Q (2 * d)
      omega
    have : Q * S + o - d * S = (Q - d) * S + o := by
      have s : Q * S = (Q - d) * S + d * S := by rw [← Nat.add_mul, Nat.sub_add_cancel ge]
      omega
    rw [this]

/-! ## One group of eight rows -/

/-- Rows `8*B + q` of a buffer of rows. -/
def group (g : Nat → W) (R B : Nat) : Nat → W := fun q => g (R * B + q)

theorem slab_congr (tw tw' : Nat → W) (d n : Nat) (g g' : Nat → W) (q : Nat)
    (hq : q < n) (hn : n % (2 * d) = 0) (hg : ∀ i, i < n → g i = g' i)
    (ht : ∀ b, b < n / (2 * d) → tw b = tw' b) :
    slab tw d g q = slab tw' d g' q := by
  have pos : 0 < 2 * d := by
    apply Nat.pos_of_ne_zero; intro z; rw [z, Nat.mod_zero] at hn; omega
  have blk : q / (2 * d) < n / (2 * d) := by
    obtain ⟨k, hk⟩ := Nat.dvd_of_mod_eq_zero hn
    rw [hk, Nat.mul_div_cancel_left _ pos]
    exact Nat.div_lt_of_lt_mul (by rw [← hk]; exact hq)
  have lo : 2 * d * (q / (2 * d)) + q % (2 * d) = q := Nat.div_add_mod q (2 * d)
  have hi : 2 * d * (q / (2 * d)) + 2 * d ≤ n := by
    obtain ⟨k, hk⟩ := Nat.dvd_of_mod_eq_zero hn
    rw [hk, Nat.mul_div_cancel_left _ pos] at blk
    have := Nat.mul_le_mul_left (2 * d) (show q / (2 * d) + 1 ≤ k from blk)
    rw [Nat.mul_add, Nat.mul_one] at this
    omega
  unfold slab
  simp only [ht _ blk]
  by_cases c : q % (2 * d) < d
  · rw [takeThen c, takeThen c, hg q hq, hg (q + d) (by omega)]
  · rw [takeElse c, takeElse c, hg q hq, hg (q - d) (by omega)]

/-- A layer whose blocks divide the group acts inside the group. -/
theorem slab_group (tw : Nat → W) (d R c : Nat) (hd : 0 < d) (hR : R = c * (2 * d))
    (g : Nat → W) (B q : Nat) :
    slab tw d g (R * B + q) = slab (fun b => tw (c * B + b)) d (group g R B) q := by
  have pos : 0 < 2 * d := by omega
  have e : R * B + q = (2 * d) * (c * B) + q := by
    rw [hR, Nat.mul_comm c, Nat.mul_assoc]
  have dv : (R * B + q) / (2 * d) = c * B + q / (2 * d) := by rw [e, Nat.mul_add_div pos]
  have md : (R * B + q) % (2 * d) = q % (2 * d) := by rw [e, Nat.mul_add_mod_self_left]
  unfold slab group
  simp only [dv, md]
  by_cases h : q % (2 * d) < d
  · rw [takeThen h, takeThen h, Nat.add_assoc]
  · rw [takeElse h, takeElse h]
    have : d ≤ q := by have := Nat.mod_le q (2 * d); omega
    have : R * B + q - d = R * B + (q - d) := by omega
    rw [this]

/-- The radix-8 list on a group is the three layers on it, element by element. -/
theorem bf8_layers (x t : Nat → W) (q : Nat) (hq : q < 8) :
    bf8 x t q =
      slab (fun b => t (3 + b)) 1 (slab (fun b => t (1 + b)) 2 (slab (fun _ => t 0) 4 x)) q := by
  have : q = 0 ∨ q = 1 ∨ q = 2 ∨ q = 3 ∨ q = 4 ∨ q = 5 ∨ q = 6 ∨ q = 7 := by omega
  rcases this with rfl | rfl | rfl | rfl | rfl | rfl | rfl | rfl <;> simp [bf8, bf, slab]

theorem bf4_layers (x t : Nat → W) (q : Nat) (hq : q < 4) :
    bf4 x t q = slab (fun b => t (1 + b)) 1 (slab (fun _ => t 0) 2 x) q := by
  have : q = 0 ∨ q = 1 ∨ q = 2 ∨ q = 3 := by omega
  rcases this with rfl | rfl | rfl | rfl <;> simp [bf4, bf, slab]

theorem bf2_layers (x t : Nat → W) (q : Nat) (hq : q < 2) :
    bf2 x t q = slab (fun _ => t 0) 1 x q := by
  have : q = 0 ∨ q = 1 := by omega
  rcases this with rfl | rfl <;> simp [bf2, bf, slab]

end MetalNtt
