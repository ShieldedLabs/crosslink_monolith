import NttPass

/-!
# The host's passes against the reference transform

`encode_in_place` (ntt.rs lines 75-99) starts at layer `start` and encodes passes of
`min(3, log_d - layer)` layers into one command buffer. Here the passes run one after
another, each on the previous one's finished buffer: that is the hypothesis on Metal
(sequential encoders of one command buffer, `wait_until_completed` before the caller
reads), stated as the meaning of `gpuRun`. Under it the passes compute the layers
`start..log_d` of `reference::transform`, each once and in order.
-/

namespace MetalNtt

/-- The `(layer, layers)` of each pass, as the `while layer < log_d` loop emits them. -/
def plan (logD : Nat) : Nat → Nat → List (Nat × Nat)
  | _, 0 => []
  | layer, fuel + 1 =>
    if layer < logD then
      (layer, min (logD - layer) 3) :: plan logD (layer + min (logD - layer) 3) fuel
    else []

/-- Words per half block at `layer`: `num_ntts << (log_d - layer - 1)`. -/
def half (n logD layer : Nat) : Nat := n * 2 ^ (logD - layer - 1)

/-- One layer of `reference::transform`. -/
def refStep (T : Nat → Nat → W) (n logD : Nat) (buf : Nat → W) (layer : Nat) : Nat → W :=
  refLayer (T layer) (half n logD layer) buf

/-- Layers `start..log_d` in order. -/
def refRun (T : Nat → Nat → W) (n logD start : Nat) (buf : Nat → W) : Nat → W :=
  (List.range' start (logD - start)).foldl (refStep T n logD) buf

/-- One dispatch: the kernel for `layers`, with stride `s * num_ntts`. -/
def passStep (T : Nat → Nat → W) (n logD : Nat) (buf : Nat → W) (pass : Nat × Nat) : Nat → W :=
  let S := n * 2 ^ (logD - pass.1 - pass.2)
  match pass.2 with
  | 1 => pass1 T pass.1 S buf
  | 2 => pass2 T pass.1 S buf
  | 3 => pass3 T pass.1 S buf
  | _ => buf

/-- The dispatches in the order the host encodes them, each completed before the next. -/
def gpuRun (T : Nat → Nat → W) (n logD start : Nat) (buf : Nat → W) : Nat → W :=
  (plan logD start (logD - start)).foldl (passStep T n logD) buf

theorem pow_step (a : Nat) : 2 ^ (a + 1) = 2 * 2 ^ a := by rw [Nat.pow_succ, Nat.mul_comm]

theorem pass_layers (T : Nat → Nat → W) (n logD : Nat) (hn : 0 < n) (buf : Nat → W)
    (layer k : Nat) (hk : k = min (logD - layer) 3) (lt : layer < logD) :
    passStep T n logD buf (layer, k) = (List.range' layer k).foldl (refStep T n logD) buf := by
  have S : 0 < n * 2 ^ (logD - layer - k) := Nat.mul_pos hn (Nat.two_pow_pos _)
  have cases : k = 1 ∨ k = 2 ∨ k = 3 := by omega
  rcases cases with rfl | rfl | rfl
  · funext w
    show pass1 T layer _ buf w = refStep T n logD buf layer w
    rw [pass1_eq _ _ _ S, Nat.one_mul]; rfl
  · funext w
    show pass2 T layer _ buf w = refStep T n logD (refStep T n logD buf layer) (layer + 1) w
    rw [pass2_eq _ _ _ S, Nat.one_mul]
    have h1 : half n logD (layer + 1) = n * 2 ^ (logD - layer - 2) := by
      unfold half; congr 2
    have h0 : half n logD layer = 2 * (n * 2 ^ (logD - layer - 2)) := by
      unfold half
      rw [show logD - layer - 1 = logD - layer - 2 + 1 by omega, pow_step, Nat.mul_left_comm]
    unfold refStep
    rw [h1, h0]
  · funext w
    show pass3 T layer _ buf w = refStep T n logD
      (refStep T n logD (refStep T n logD buf layer) (layer + 1)) (layer + 1 + 1) w
    rw [pass3_eq _ _ _ S, Nat.one_mul]
    have h2 : half n logD (layer + 1 + 1) = n * 2 ^ (logD - layer - 3) := by
      unfold half; congr 2
    have h1 : half n logD (layer + 1) = 2 * (n * 2 ^ (logD - layer - 3)) := by
      unfold half
      rw [show logD - (layer + 1) - 1 = logD - layer - 3 + 1 by omega, pow_step, Nat.mul_left_comm]
    have h0 : half n logD layer = 4 * (n * 2 ^ (logD - layer - 3)) := by
      unfold half
      rw [show logD - layer - 1 = logD - layer - 3 + 1 + 1 by omega, pow_step, pow_step]
      rw [Nat.mul_left_comm, Nat.mul_left_comm n 2, ← Nat.mul_assoc 2 2]
    unfold refStep
    rw [h2, h1, h0]

/-- The passes are the layers `start..log_d`, each once and in order. -/
theorem plan_layers (logD : Nat) : ∀ fuel layer, logD - layer ≤ fuel →
    (plan logD layer fuel).flatMap (fun pass => List.range' pass.1 pass.2) =
      List.range' layer (logD - layer) := by
  intro fuel
  induction fuel with
  | zero =>
    intro layer h
    have : logD - layer = 0 := by omega
    simp [plan, this]
  | succ fuel ih =>
    intro layer h
    unfold plan
    by_cases lt : layer < logD
    · rw [takeThen lt, List.flatMap_cons, ih _ (by omega)]
      have e : logD - layer = min (logD - layer) 3 + (logD - (layer + min (logD - layer) 3)) := by
        omega
      conv => rhs; rw [e]
      exact (List.range'_append_1 ..)
    · rw [takeElse lt]
      have : logD - layer = 0 := by omega
      simp [this]

/-- Dispatches run in order, each on the last one's result, compute the reference layers
`start..log_d`. Any nonempty row width; any `start <= log_d`. -/
theorem gpu_eq_ref (T : Nat → Nat → W) (n logD : Nat) (hn : 0 < n) :
    ∀ fuel layer buf, logD - layer ≤ fuel →
      (plan logD layer fuel).foldl (passStep T n logD) buf =
        (List.range' layer (logD - layer)).foldl (refStep T n logD) buf := by
  intro fuel
  induction fuel with
  | zero =>
    intro layer buf h
    have : logD - layer = 0 := by omega
    simp [plan, this]
  | succ fuel ih =>
    intro layer buf h
    unfold plan
    by_cases lt : layer < logD
    · rw [takeThen lt, List.foldl_cons, ih _ _ (by omega),
        pass_layers T n logD hn buf layer _ rfl lt, ← List.foldl_append]
      have e : logD - layer = min (logD - layer) 3 + (logD - (layer + min (logD - layer) 3)) := by
        omega
      conv => rhs; rw [e]
      rw [List.range'_append_1]
    · rw [takeElse lt]
      have : logD - layer = 0 := by omega
      simp [this]

theorem run_eq (T : Nat → Nat → W) (n logD start : Nat) (hn : 0 < n) (buf : Nat → W) :
    gpuRun T n logD start buf = refRun T n logD start buf :=
  gpu_eq_ref T n logD hn _ _ buf (Nat.le_refl _)

/-- The blit before the passes: copy `b` of block 0, for `1 <= b < 2^start`, lies after
block 0 and inside the buffer, and two copies do not overlap. -/
theorem blit_ranges {blk start b : Nat} (hb1 : 1 ≤ b) (hb : b < 2 ^ start) :
    blk ≤ b * blk ∧ b * blk + blk ≤ 2 ^ start * blk ∧
      ∀ b', b < b' → b * blk + blk ≤ b' * blk := by
  refine ⟨?_, ?_, ?_⟩
  · have := Nat.mul_le_mul_right blk hb1; omega
  · have := Nat.mul_le_mul_right blk (show b + 1 ≤ 2 ^ start from hb)
    rw [Nat.add_mul, Nat.one_mul] at this; exact this
  · intro b' lt
    have := Nat.mul_le_mul_right blk (show b + 1 ≤ b' from lt)
    rw [Nat.add_mul, Nat.one_mul] at this; exact this

end MetalNtt
