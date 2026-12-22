module
public import Std

/-!
Little-endian fields and the two equivalent schedules for sampled positions.
The sampler is arbitrary, including effectful sampling from a transcript.
-/
@[expose] public section
namespace Compact.PositionBits

def field (x d j : Nat) := (x >>> (j*d)) % 2^d

def pack (a b c : Nat) := a + 2^64*b + 2^128*c

theorem bit (x d j i : Nat) :
    (field x d j).testBit i = (decide (i < d) && x.testBit (j*d+i)) := by
  rw [field,Nat.testBit_mod_two_pow,Nat.testBit_shiftRight]

theorem fits {j d : Nat} (pos : 0 < d) (full : j < 192/d) : j*d + d ≤ 192 := by
  have := (Nat.le_div_iff_mul_le pos).mp (show j+1 ≤ 192/d from full)
  rwa [Nat.succ_mul] at this

theorem truncate (x offset d bits : Nat) (endAt : offset+d ≤ bits) :
    ((x % 2^bits) >>> offset) % 2^d = (x >>> offset) % 2^d := by
  apply Nat.eq_of_testBit_eq
  intro i
  by_cases inField : i < d
  · have live : offset+i < bits := by omega
    simp [Nat.testBit_mod_two_pow,Nat.testBit_shiftRight,inField,live]
  · simp [Nat.testBit_mod_two_pow,inField]

/-- Converting even an unbounded model challenge to its three low limbs
    preserves every complete group. -/
theorem split_low (x d j : Nat) (pos : 0 < d) (full : j < 192/d) :
    field (pack (x%2^64) (x/2^64%2^64) (x/2^128%2^64)) d j = field x d j := by
  have eq : pack (x%2^64) (x/2^64%2^64) (x/2^128%2^64) = x%2^192 := by
    unfold pack
    omega
  rw [eq,field,field,truncate _ _ _ _ (fits pos full)]

theorem first (a b c d start : Nat) (ha : a < 2^64) (hb : b < 2^64)
    (depth : d ≤ 64) (s : start < 64) :
    ((a + 2^64*b) >>> start) % 2^d = (pack a b c >>> start) % 2^d := by
  have eq : a + 2^64*b = pack a b c % 2^128 := by unfold pack; omega
  rw [eq,truncate _ _ _ _ (by omega)]

theorem second (a b c d start : Nat) (ha : a < 2^64) (s : 64 ≤ start) :
    ((b + 2^64*c) >>> (start-64)) % 2^d = (pack a b c >>> start) % 2^d := by
  have eq : pack a b c >>> 64 = b + 2^64*c := by rw [Nat.shiftRight_eq_div_pow,pack]; omega
  rw [← eq, ← Nat.shiftRight_add,Nat.add_sub_of_le s]

theorem third (a b c d start : Nat) (ha : a < 2^64) (hb : b < 2^64)
    (s : 128 ≤ start) :
    (c >>> (start-128)) % 2^d = (pack a b c >>> start) % 2^d := by
  have eq : pack a b c >>> 128 = c := by rw [Nat.shiftRight_eq_div_pow,pack]; omega
  generalize pack a b c = z at *
  rw [← eq, ← Nat.shiftRight_add,Nat.add_sub_of_le s]

/-- No filtering or deduplication. This is the ordered prefix of one draw. -/
def indices (x d size : Nat) : List Nat := (List.range' 0 size).map (field x d)

theorem part (x d size k : Nat) :
    indices x d (min size k) = (indices x d size).take k := by
  unfold indices
  rw [← List.map_take]
  by_cases h : size ≤ k
  · rw [Nat.min_eq_left h,List.take_range'_of_length_le h]
  · rw [Nat.min_eq_right (by omega),List.take_range'_of_length_ge (by omega)]

theorem append_prefix (x d batch cap : Nat) (xs : List Nat) :
    xs.take cap ++ indices x d (min batch (cap - (xs.take cap).length)) =
      (xs ++ indices x d batch).take cap := by
  rw [part,List.take_append,List.length_take,show cap - min cap xs.length = cap - xs.length by omega]

theorem draw_count (n b : Nat) (positive : 0 < b) :
    n ≤ ((n+b-1)/b)*b ∧ ∀ i < (n+b-1)/b, i*b < n := by
  have bound := (Nat.div_lt_iff_lt_mul positive).mp (Nat.lt_succ_self ((n+b-1)/b))
  rw [Nat.succ_mul] at bound
  refine ⟨by omega,?_⟩
  intro i hi
  have h := (Nat.le_div_iff_mul_le positive).mp (show i+1 ≤ (n+b-1)/b from hi)
  rw [Nat.succ_mul] at h
  omega


variable {m : Type → Type} [Monad m]

/-- Rust order. One sample per batch, and no extraction past the requested
    prefix in the final batch. The order list supplies loop iterations. -/
def bounded (sample : m Nat) (read : Nat → Nat → m (List Nat)) (d cap : Nat) :
    List Nat → List Nat → m (List Nat)
  | [], out => pure out
  | _::is, out => do
    let x ← sample
    let part ← read x (min (192/d) (cap - out.length))
    bounded sample read d cap is (out ++ part)

/-- The independent reader prepends all positions and takes a prefix
    after reversing. With the actual sampler this is its literal loop. -/
def full (sample : m Nat) (d cap : Nat) (is acc : List Nat) : m (List Nat) := do
  let out ← forIn is acc (fun _ result => do
    let x ← sample
    let next ← forIn (List.range' 0 (192/d)) result (fun j prev =>
      pure (.yield (field x d j :: prev)))
    pure (.yield next))
  pure (out.reverse.take cap)

variable [LawfulMonad m]

private theorem inner (x d : Nat) (is acc : List Nat) :
    (forIn is acc (fun j prev => pure (.yield (field x d j :: prev))) : m (List Nat)) =
      pure ((is.map (field x d)).reverse ++ acc) := by
  induction is generalizing acc with
  | nil => simp
  | cons i is ih =>
    simp only [List.forIn_cons,pure_bind]
    rw [ih]
    simp

/-- The same number of samples, in the same order, yields the same list
    with the same repetitions. The proof is parametric in sampler effects. -/
theorem bounded_eq (sample : m Nat) (read : Nat → Nat → m (List Nat)) (d cap : Nat)
    (exact_read : ∀ x n, n ≤ 192/d → read x n = pure (indices x d n))
    (is acc : List Nat) :
    bounded sample read d cap is (acc.reverse.take cap) = full sample d cap is acc := by
  induction is generalizing acc with
  | nil => simp [bounded,full]
  | cons i is ih =>
    rw [bounded,full,List.forIn_cons]
    simp only [bind_assoc]
    apply congrArg (fun k => sample >>= k)
    funext x
    rw [exact_read _ _ (Nat.min_le_left ..),inner]
    simp only [pure_bind]
    rw [append_prefix]
    have eq := ih ((indices x d (192/d)).reverse ++ acc)
    rw [List.reverse_append,List.reverse_reverse] at eq
    exact eq

end Compact.PositionBits
