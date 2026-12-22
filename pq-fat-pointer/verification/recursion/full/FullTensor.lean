module
public import Wiring

/-!
The point-selector branch of `Tape::transpose` in
`engine/src/flat/full/arith.rs`. This is an algebraic correspondence proof
for the gate weights and the destination-wise accumulation. The structured
gate slice has no compact dot ranges. The dense selector branch for signer
terms is unchanged. Equality of the implementation's field operations and
the extracted control flow with this model is a separate obligation.
-/

@[expose] public section
namespace Compact.Tensor
open FatPointer.Wiring

variable {F : Type} [CommSemiring F]

/-- The dense reference. This also admits arbitrary, non-product selectors. -/
structure Weights (F : Type) where
  a : F
  b : F
  c : F

def dense (e rho beta mix : F) : Weights F :=
  let base := mix * e
  let a := base * rho
  ⟨a, base * beta, a * (beta * beta)⟩

structure Factors (F : Type) where
  x : F
  y : F
  z : F
  w : F
  p : F

/-- The block uses the high factors once. Gate lanes reuse the low factors.
No inversion or cancellation is required for zero coins. -/
def factors (eHi rHi p rLo beta mix : F) : Factors F :=
  let base := mix * eHi
  let x := base * rHi
  ⟨x, base * beta, x * (beta * beta), rLo * p, p⟩

def Factors.weights (f : Factors F) : Weights F :=
  ⟨f.x * f.w, f.y * f.p, f.z * f.w⟩

def Factors.merged (f : Factors F) : F :=
  (f.x + f.z) * f.w + f.y * f.p

theorem expand (eHi rHi p rLo beta mix : F) :
    (factors eHi rHi p rLo beta mix).weights =
      dense (eHi * p) (rHi * rLo) beta mix := by
  simp only [Factors.weights, factors, dense]
  congr 1 <;> ring

/-- The diagonal gate has one destination. Its weight is the sum of all
three contributions, including when that destination denotes a constant. -/
theorem merge (f : Factors F) :
    f.merged = f.weights.a + f.weights.b + f.weights.c := by
  simp only [Factors.merged, Factors.weights]
  ring

/-- Low bits select the lane and high bits select the block. -/
theorem split_eq (p : List F) {d : ℕ} (h : d ≤ p.length) (i : ℕ) :
    eqWeight p i =
      eqWeight (p.drop d) (i / 2 ^ d) * eqWeight (p.take d) (i % 2 ^ d) := by
  have split := eqWeight_append (p.take d) (p.drop d) i
  rw [List.take_append_drop, List.length_take_of_le h] at split
  exact split

def atLane (p r : List F) (d block lane : ℕ) (beta mix : F) : Factors F :=
  factors (eqWeight (p.drop d) block) (eqWeight (r.drop d) block)
    (eqWeight (p.take d) lane) (eqWeight (r.take d) lane) beta mix

def reference (p r : List F) (i : ℕ) (beta mix : F) :=
  dense (eqWeight p i) (eqWeight r i) beta mix

def factored (p r : List F) (d i : ℕ) (beta mix : F) :=
  atLane p r d (i / 2 ^ d) (i % 2 ^ d) beta mix

/-- All three coefficients, at every gate index, for any split width. -/
theorem weights_eq {p r : List F} (same : r.length = p.length)
    {d : ℕ} (h : d ≤ p.length) (i : ℕ) (beta mix : F) :
    (factored p r d i beta mix).weights = reference p r i beta mix := by
  have hr : d ≤ r.length := by omega
  unfold factored atLane reference
  rw [expand, split_eq p h, split_eq r hr]

/-- The short final chunk obeys the same indexing. Only live lanes are
enumerated by the gate slice. The high lookup is always within bounds. -/
theorem coordinates {n d len i : ℕ} (hd : d ≤ len) (cap : n ≤ 2 ^ len) (hi : i < n) :
    let width := 2 ^ d
    let block := i / width
    let lane := i % width
    block < 2 ^ (len - d) ∧ lane < min width (n - block * width) ∧
      block * width + lane = i := by
  dsimp only
  have pos : 0 < 2 ^ d := Nat.two_pow_pos d
  have bound : i < 2 ^ (len - d) * 2 ^ d := by
    rw [← pow_add, Nat.sub_add_cancel hd]
    omega
  have lane := Nat.mod_lt i pos
  have identity := Nat.div_add_mod' i (2 ^ d)
  exact ⟨(Nat.div_lt_iff_lt_mul pos).mpr bound, by omega, identity⟩

/-- Conversely, every lane visited is a real gate and has a unique index. -/
theorem live_gate {block lane n d : ℕ}
    (valid : lane < min (2 ^ d) (n - block * 2 ^ d)) :
    let i := block * 2 ^ d + lane
    i < n ∧ i / 2 ^ d = block ∧ i % 2 ^ d = lane := by
  dsimp only
  have hl : lane < 2 ^ d := by omega
  refine ⟨by omega, ?_, ?_⟩
  · rw [Nat.add_comm, Nat.add_mul_div_right _ _ (Nat.two_pow_pos d),
      Nat.div_eq_of_lt hl, Nat.zero_add]
  · rw [Nat.mul_add_mod_self_right, Nat.mod_eq_of_lt hl]

/-- A zero ID denotes CONST. The identity ONE is separately routed to bias.
A wide auxiliary has three physically consecutive destinations. -/
inductive Port
  | zero
  | one
  | localWire (index : ℕ)
  | hash (index : ℕ)
  | aux (index : ℕ)
  | wide (index : ℕ)
  deriving DecidableEq

structure Gate where
  a : Port
  b : Port
  c : Port

inductive Target
  | bias
  | localWire (index : ℕ)
  | stack (index : ℕ)
  deriving DecidableEq

structure Context (F : Type) where
  hash : ℕ
  start : ℕ
  y : F

abbrev Acc (F : Type) := Target → F

def pick (t u : Target) : F := if t = u then 1 else 0

def coefficient (ctx : Context F) (t : Target) : Port → F
  | .zero => 0
  | .one => pick t .bias
  | .localWire i => pick t (.localWire i)
  | .hash i => pick t (.stack (ctx.hash + i))
  | .aux i => pick t (.stack (ctx.start + i))
  | .wide i =>
    let j := ctx.start + i
    pick t (.stack j) + ctx.y * pick t (.stack (j + 1)) +
      ctx.y * ctx.y * pick t (.stack (j + 2))

def send (ctx : Context F) (dst : Acc F) (a : Port) (w : F) : Acc F :=
  fun t => dst t + w * coefficient ctx t a

def three (ctx : Context F) (dst : Acc F) (g : Gate) (w : Weights F) : Acc F :=
  send ctx (send ctx (send ctx dst g.a w.a) g.b w.b) g.c w.c

def dispatch (ctx : Context F) (dst : Acc F) (g : Gate) (f : Factors F) : Acc F :=
  if g.a = .zero ∧ g.b = .zero then
    send ctx dst g.c (f.z * f.w)
  else if g.a = g.b ∧ g.b = g.c then
    send ctx dst g.a f.merged
  else
    three ctx dst g f.weights

/-- Coefficients agree on every destination before any subsequent linear
operation, without choosing values for the wires. Covers both fast paths. -/
theorem dispatch_eq (ctx : Context F) (dst : Acc F) (g : Gate) (f : Factors F) :
    dispatch ctx dst g f = three ctx dst g f.weights := by
  unfold dispatch
  split
  · next h =>
    funext t
    simp [three, send, h.1, h.2, coefficient, Factors.weights]
  · split
    · next h =>
      funext t
      simp only [three, send, h.1, h.2, merge]
      ring
    · rfl

def run (step : ℕ → Acc F → Gate → Acc F) : ℕ → Acc F → List Gate → Acc F
  | _, dst, [] => dst
  | i, dst, g :: gs => run step (i + 1) (step i dst g) gs

def denseStep (ctx : Context F) (p r : List F) (beta mix : F)
    (i : ℕ) (dst : Acc F) (g : Gate) :=
  three ctx dst g (reference p r i beta mix)

def pointStep (ctx : Context F) (p r : List F) (beta mix : F)
    (i : ℕ) (dst : Acc F) (g : Gate) :=
  dispatch ctx dst g (factored p r (min p.length 9) i beta mix)

/-- A tape may be arbitrarily short and may revisit destinations. The two
implementations produce identical local, stack and bias accumulators. -/
theorem tape (ctx : Context F) {p r : List F} (same : r.length = p.length)
    (beta mix : F) (dst : Acc F) (gs : List Gate) :
    run (pointStep ctx p r beta mix) 0 dst gs =
      run (denseStep ctx p r beta mix) 0 dst gs := by
  have step : pointStep ctx p r beta mix = denseStep ctx p r beta mix := by
    funext i acc g
    unfold pointStep denseStep
    rw [dispatch_eq, weights_eq same (Nat.min_le_left _ _)]
  rw [step]

/-- A shared reverse-linear pass and final target update receive exactly
the same inputs. This statement does not establish the correctness of the
shared pass itself. -/
theorem finish {A : Type} (tail : Acc F → A) (ctx : Context F)
    {p r : List F} (same : r.length = p.length) (beta mix : F) (dst : Acc F) (gs : List Gate) :
    tail (run (pointStep ctx p r beta mix) 0 dst gs) =
      tail (run (denseStep ctx p r beta mix) 0 dst gs) :=
  congrArg tail (tape ctx same beta mix dst gs)

/-- The serial doubling routine starts from one. Split storage into a
lower half updated by addition and a newly written upper half. -/
def double (es : List F) (x : F) :=
  es.map (fun a => a + a * x) ++ es.map (fun a => a * x)

def serial (p : List F) := p.foldl double [1]

theorem serial_append (p : List F) (x : F) :
    serial (p ++ [x]) = double (serial p) x := by
  simp [serial, List.foldl_append]

theorem serial_length (p : List F) : (serial p).length = 2 ^ p.length := by
  induction p using List.reverseRecOn with
  | nil => rfl
  | append_singleton p x ih =>
    rw [serial_append]
    simp only [double, List.length_append, List.length_map, List.length_singleton, ih, pow_succ]
    omega

theorem serial_entry (p : List F) {i : ℕ} (hi : i < 2 ^ p.length) :
    (serial p)[i]? = some (eqWeight p i) := by
  induction p using List.reverseRecOn generalizing i with
  | nil =>
    have h : i = 0 := by simp at hi; omega
    subst i
    rfl
  | append_singleton p x ih =>
    simp only [List.length_append, List.length_singleton, pow_succ] at hi
    rw [serial_append, double, eqWeight_append]
    by_cases low : i < 2 ^ p.length
    · rw [List.getElem?_append_left (by simpa only [List.length_map, serial_length] using low),
        List.getElem?_map, ih low, Nat.div_eq_of_lt low, Nat.mod_eq_of_lt low]
      simp only [Option.map_some, eqWeight]
      congr 1
      norm_num
      ring
    · have div : i / 2 ^ p.length = 1 := by
        apply Nat.div_eq_of_lt_le <;> omega
      have rem : i % 2 ^ p.length = i - 2 ^ p.length := by
        have h := Nat.div_add_mod' i (2 ^ p.length)
        rw [div, one_mul] at h
        omega
      rw [List.getElem?_append_right (by simp only [List.length_map, serial_length]; omega),
        List.length_map, serial_length, List.getElem?_map, ih (by omega), div, rem]
      simp only [Option.map_some, eqWeight]
      congr 1
      norm_num
      ring

/-- Load only the four entries required at this gate. A failed lookup
propagates instead of supplying a placeholder field element. -/
def load (p r : List F) (d i : ℕ) (beta mix : F) : Option (Factors F) := do
  let e ← (serial (p.drop d))[i / 2 ^ d]?
  let h ← (serial (r.drop d))[i / 2 ^ d]?
  let v ← (serial (p.take d))[i % 2 ^ d]?
  let l ← (serial (r.take d))[i % 2 ^ d]?
  return factors e h v l beta mix

theorem loaded {p r : List F} (same : r.length = p.length)
    {i d : ℕ} (hd : d ≤ p.length) (hi : i < 2 ^ p.length) (beta mix : F) :
    load p r d i beta mix = some (factored p r d i beta mix) := by
  have hr : d ≤ r.length := by omega
  have block : i / 2 ^ d < 2 ^ (p.length - d) :=
    (coordinates hd (Nat.le_refl _) hi).1
  have lane := Nat.mod_lt i (Nat.two_pow_pos d)
  unfold load
  rw [serial_entry (p.drop d) (by simpa only [List.length_drop] using block),
      serial_entry (r.drop d) (by simpa only [List.length_drop, same] using block),
      serial_entry (p.take d) (by simpa only [List.length_take_of_le hd] using lane),
      serial_entry (r.take d) (by simpa only [List.length_take_of_le hr] using lane)]
  rfl

/-- Reading the unsplit dense tables gives the same three weights as
reading the four small tables. Bounds are obtained from the slice length. -/
theorem dense_serial {p r : List F} (same : r.length = p.length)
    {i d : ℕ} (hd : d ≤ p.length) (hi : i < 2 ^ p.length) (beta mix : F) :
    (load p r d i beta mix).map Factors.weights =
      (do
        let e ← (serial p)[i]?
        let rho ← (serial r)[i]?
        return dense e rho beta mix) := by
  have hr : i < 2 ^ r.length := by rw [same]; exact hi
  rw [loaded same hd hi, Option.map_some, weights_eq same hd, serial_entry p hi,
    serial_entry r hr]
  rfl

/-- Process the live slice only. A final block need not fill all 512 lanes. -/
def checked (ctx : Context F) (p r : List F) (beta mix : F) :
    ℕ → Acc F → List Gate → Option (Acc F)
  | _, dst, [] => some dst
  | i, dst, g :: gs => do
    let f ← load p r (min p.length 9) i beta mix
    checked ctx p r beta mix (i + 1) (dispatch ctx dst g f) gs

theorem checked_eq (ctx : Context F) {p r : List F} (same : r.length = p.length)
    (beta mix : F) (dst : Acc F) (gs : List Gate) {i : ℕ}
    (cap : i + gs.length ≤ 2 ^ p.length) :
    checked ctx p r beta mix i dst gs =
      some (run (denseStep ctx p r beta mix) i dst gs) := by
  induction gs generalizing i dst with
  | nil => rfl
  | cons g gs ih =>
    rw [List.length_cons] at cap
    have live : i < 2 ^ p.length := by omega
    rw [checked, loaded same (Nat.min_le_left _ _) live, run]
    change checked ctx p r beta mix (i + 1)
      (dispatch ctx dst g (factored p r (min p.length 9) i beta mix)) gs = _
    rw [dispatch_eq, weights_eq same (Nat.min_le_left _ _)]
    exact ih _ (by omega)

end Compact.Tensor
