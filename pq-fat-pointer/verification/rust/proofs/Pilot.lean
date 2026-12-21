module

public import Pilot.Header
public import Pilot.Rows
public import Pilot.Tally

/-!
# Portable Rust flat roster admission

`prefix_len_spec` uses Aeneas's total specification. Every pair of machine
slices returns a value. Zero is the only rejection code, and every positive
return is exactly the prefix length described by `Pilot.Admits`. Neither a
panic nor a diverging execution can satisfy the postcondition.
-/

@[expose] public section
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP Pilot

namespace RustPilot

private theorem reject {s p : List UInt8} (h : ∀ k, ¬ Admits s p k) :
    ok 0#usize ⦃ r => ∀ k : Nat, Admits s p k ↔ r.val = k ∧ 0 < k ⦄ := by
  simp only [spec_ok]
  intro k
  exact iff_of_false (h k) (by simp_all)

set_option maxHeartbeats 2000000 in
theorem prefix_len_spec (s p : Slice U8) :
    RustRoster.prefix_len s p ⦃ r => ∀ k : Nat,
      Admits (bytes s) (bytes p) k ↔ r.val = k ∧ 0 < k ⦄ := by
  unfold RustRoster.prefix_len
  dsimp only
  split
  · have h : s.val.length ≠ 238 := by scalar_tac
    apply reject
    simp [Admits, h]
  have hs : s.val.length = 238 := by scalar_tac
  split
  · have h : ¬ p.val.length ≤ 1048576 := by scalar_tac
    apply reject
    simp [Admits, h]
  have hp : p.val.length ≤ 1048576 := by scalar_tac
  apply spec_bind (nonzero_height_spec s hs)
  intro height hh
  split
  case isFalse he =>
    apply reject
    intro k had
    exact he (hh.mpr had.2.2.1)
  rename_i he
  have hheight := hh.mp he
  step as ⟨top, htop⟩
  have top_eq : byte (bytes s) 75 = top.val := by
    rw [byte_eq _ _ (by omega), htop]
  split
  · have h : top.val < 128 := by scalar_tac
    apply reject
    intro k had
    have low := had.2.2.2.1
    omega
  have htop' : 128 ≤ top.val := by scalar_tac
  apply spec_bind (u16_at_spec s 76#usize (by scalar_tac))
  intro n hn
  have n_eq : u16 (bytes s) 76 = n.val := by simpa using hn.symm
  split
  · have h : n.val = 0 := by scalar_tac
    apply reject
    simp [Admits, n_eq, h]
  have hpos : 0 < n.val := by scalar_tac
  split
  · have h : ¬ n.val ≤ 1024 := by scalar_tac
    apply reject
    simp [Admits, n_eq, h]
  have hn' : n.val ≤ 1024 := by scalar_tac
  step as ⟨roster, hroster⟩
  split
  · have h : p.val.length < roster.val := by scalar_tac
    apply reject
    intro k had
    unfold Admits at had
    rw [n_eq] at had
    obtain ⟨_, hplen, _, _, _, _, _, _, _, _, hk, hlen⟩ := had
    rw [bytes_length] at hlen
    omega
  have hp' : 52 * n.val ≤ p.val.length := by scalar_tac
  apply spec_bind (clean_tail_spec s n hs)
  intro clean hcl
  split
  case isFalse h =>
    apply reject
    intro k had
    unfold Admits at had
    rw [n_eq] at had
    exact h (hcl.mpr had.2.2.2.2.2.2.1)
  rename_i h
  have hclean := hcl.mp h
  apply spec_bind (valid_rows_spec p n hn' hp')
  intro valid hv
  split
  case isFalse h =>
    apply reject
    intro k had
    unfold Admits at had
    rw [n_eq] at had
    obtain ⟨_, _, _, _, _, _, _, weights, keys, _⟩ := had
    exact h (hv.mpr ⟨weights, keys⟩)
  rename_i h
  obtain ⟨hw, hk⟩ := hv.mp h
  apply spec_bind (tally_spec s p n hs hn' hp')
  rintro ⟨t, a, c⟩ ⟨ht, ha, hc⟩
  obtain ⟨ht', ha', hc'⟩ := totals_bound (bytes s) (bytes p) n.val
  step as ⟨lhs, hl⟩
  step as ⟨rhs, hr⟩
  split
  · have h : lhs.val ≤ rhs.val := by scalar_tac
    apply reject
    intro k had
    unfold Admits at had
    rw [n_eq] at had
    obtain ⟨_, _, _, _, _, _, _, _, _, hq, _⟩ := had
    omega
  have hq : 3 * signed (bytes s) (bytes p) n.val > 2 * total (bytes p) n.val := by scalar_tac
  step as ⟨hints, hhints⟩
  step as ⟨used, hu⟩
  have heq : used.val = 52 * n.val + 80 * count (bytes s) n.val := by omega
  split
  · have h : p.val.length < used.val := by scalar_tac
    apply reject
    intro k had
    unfold Admits at had
    rw [n_eq] at had
    obtain ⟨_, _, _, _, _, _, _, _, _, _, eq, len⟩ := had
    rw [bytes_length] at len
    omega
  have hused : used.val ≤ p.val.length := by scalar_tac
  rw [spec_ok]
  intro k
  unfold Admits
  rw [n_eq, bytes_length, bytes_length]
  constructor
  · rintro ⟨_, _, _, _, _, _, _, _, _, _, eq, _⟩
    omega
  · rintro ⟨rfl, _⟩
    exact ⟨hs, hp, hheight, top_eq.symm ▸ htop', hpos, hn', hclean, hw, hk, hq, heq, hused⟩

/-- Reconstitute an Aeneas byte slice, preserving all byte values. The only
    premise is that the length can be represented on this target. -/
def asSlice (b : List UInt8) (h : b.length ≤ Usize.max) : Slice U8 :=
  Slice.from (b.map (fun x => (⟨x.toBitVec⟩ : U8))) (by simpa)

@[simp] theorem bytes_asSlice (b : List UInt8) (h : b.length ≤ Usize.max) :
    bytes (asSlice b h) = b := by
  simp [bytes, asSlice, Function.comp_def]

theorem prefix_len_bytes (s p : List UInt8)
    (hs : s.length ≤ Usize.max) (hp : p.length ≤ Usize.max) :
    RustRoster.prefix_len (asSlice s hs) (asSlice p hp) ⦃ r => ∀ k : Nat,
      Admits s p k ↔ r.val = k ∧ 0 < k ⦄ := by
  simpa only [bytes_asSlice] using prefix_len_spec (asSlice s hs) (asSlice p hp)

private theorem zero_voters (s p : List UInt8) (n : Nat) :
    count s n = 0 → signed s p n = 0 := by
  induction n with
  | zero => simp [signed]
  | succ n ih =>
    obtain ⟨_, ha, hc⟩ := totals_succ s p n
    rw [ha, hc]
    split
    · omega
    · simpa using ih

/-- Successful results split the proof at the exact row and hint boundaries.
The remaining bytes are available intact to the rest of the verifier. -/
theorem prefix_len_bounds (s p : Slice U8) :
    RustRoster.prefix_len s p ⦃ r =>
      r.val = 0 ∨
      (132 ≤ r.val ∧ r.val ≤ 135168 ∧ r.val ≤ p.val.length ∧
       ∃ rows hints : List UInt8,
         rows.length = 52 * u16 (bytes s) 76 ∧
         hints.length = 80 * count (bytes s) (u16 (bytes s) 76) ∧
         r.val = rows.length + hints.length ∧
         bytes p = rows ++ hints ++ (bytes p).drop r.val ∧
         r.val + ((bytes p).drop r.val).length = p.val.length) ⦄ := by
  apply spec_mono (prefix_len_spec s p)
  intro r hr
  by_cases hz : r.val = 0
  · exact Or.inl hz
  have had := (hr r.val).mpr ⟨rfl, Nat.pos_of_ne_zero hz⟩
  obtain ⟨_, _, _, _, hmin, hmax, _, _, _, hq, hsize, hlen⟩ := had
  generalize u16 (bytes s) 76 = n at hq hmin hmax hsize ⊢
  have hcount : 0 < count (bytes s) n := by
    apply Nat.pos_of_ne_zero
    intro none
    have := zero_voters (bytes s) (bytes p) n none
    omega
  have hbound := (totals_bound (bytes s) (bytes p) n).2.2
  let rows := ((bytes p).take r.val).take (52 * n)
  let hints := ((bytes p).take r.val).drop (52 * n)
  have hrows : rows.length = 52 * n := by
    simp only [rows, List.length_take]
    omega
  have hhints : hints.length = 80 * count (bytes s) n := by
    simp only [hints, List.length_drop, List.length_take]
    omega
  have hl : (bytes p).length = p.val.length := bytes_length _
  refine Or.inr ⟨by omega, by omega, by omega, rows, hints, hrows, hhints,
    by omega, ?_, ?_⟩
  · unfold rows hints
    rw [List.take_append_drop, List.take_append_drop]
  · rw [List.length_drop]
    omega

open Aeneas.Data.ListN

/-- Carry the natural number length together with each partial slice.
    The test adapter uses this operation to construct large inputs. -/
def pack (b : List UInt8) : Σ n, ListN U8 n :=
  b.foldr (fun x out => ⟨out.1 + 1, .cons ⟨x.toBitVec⟩ out.2⟩) ⟨0, .nil⟩

theorem pack_list (b : List UInt8) :
    (pack b).2.toList = b.map (fun x => (⟨x.toBitVec⟩ : U8)) := by
  induction b with
  | nil => rfl
  | cons x xs ih => exact congrArg (List.cons _) ih

theorem pack_length (b : List UInt8) : (pack b).1 = b.length := by
  induction b with
  | nil => rfl
  | cons x xs ih => exact congrArg Nat.succ ih

def packedSlice (b : List UInt8) (h : b.length ≤ Usize.max) : Slice U8 :=
  let out := pack b
  ⟨out.1, out.2, (pack_length b).trans_le h⟩

theorem packed_eq (b : List UInt8) (h : b.length ≤ Usize.max) :
    packedSlice b h = asSlice b h := by
  apply Slice.ext
  rw [asSlice, Slice.from_val]
  exact pack_list b


/-- Execute the unmodified extracted function. A normal rejection is
    `some 0`. A panic or divergent result must never count as a rejection. -/
def execute (s p : List UInt8) (hs : s.length ≤ Usize.max) (hp : p.length ≤ Usize.max) :
    Option Nat :=
  match Aeneas.Std.Result.match (RustRoster.prefix_len (packedSlice s hs) (packedSlice p hp)) with
  | .ok r => some r.val
  | _ => none

theorem execute_correct (s p : List UInt8) (hs : s.length ≤ Usize.max)
    (hp : p.length ≤ Usize.max) :
    ∃ r, execute s p hs hp = some r ∧ ∀ k : Nat,
      Pilot.Admits s p k ↔ r = k ∧ 0 < k := by
  have done := prefix_len_bytes s p hs hp
  rw [execute, packed_eq, packed_eq]
  generalize RustRoster.prefix_len (asSlice s hs) (asSlice p hp) = res at *
  cases res using Result.cases with
  | ret r => exact ⟨r.val, by simp, (spec_ok r).mp done⟩
  | vis i k => simp at done
  | div => simp at done

/-- The two outer cases distinguish a normal rejection from the three
    byte sequences returned by the Rust admission function. -/
def readParts : Option (Slice U8 × Slice U8 × Slice U8) →
    Option (List UInt8 × List UInt8 × List UInt8)
  | none => none
  | some (rows, hints, body) => some (bytes rows, bytes hints, bytes body)

def partition (s p : List UInt8) (used : Nat) :
    Option (List UInt8 × List UInt8 × List UInt8) :=
  if used = 0 then none else
    let width := 52 * u16 s 76
    some ((p.take used).take width, (p.take used).drop width, p.drop used)

/-- A correct offset is sufficient to justify both Rust slice operations.
    The proof gives their exact contents, including an empty proof body. -/
theorem admit_spec (s p : Slice U8) :
    RustRoster.admit s p ⦃ out =>
      ∃ k, (∀ j : Nat, Admits (bytes s) (bytes p) j ↔ k = j ∧ 0 < j) ∧
        readParts out = partition (bytes s) (bytes p) k ⦄ := by
  unfold RustRoster.admit
  apply spec_bind (prefix_len_spec s p)
  intro used right
  split
  · have eq : used.val = 0 := by scalar_tac
    rw [spec_ok]
    exact ⟨used.val, right, by simp [partition, readParts, eq]⟩
  have pos : 0 < used.val := by scalar_tac
  obtain ⟨hs, _, _, _, _, hn, _, _, _, _, eq, fits⟩ :=
    (right _).mpr ⟨rfl, pos⟩
  rw [bytes_length] at hs fits
  step as ⟨part, body, plen, _, first, last⟩
  apply spec_bind (u16_at_spec s 76#usize (by scalar_tac))
  intro i hi
  have size : i.val = u16 (bytes s) 76 := by simpa using hi
  step as ⟨width, product⟩
  have cut : width.val = 52 * u16 (bytes s) 76 := by scalar_tac
  step as ⟨rows, hints, _, _, front, back⟩
  refine ⟨used.val, right, ?_⟩
  simp only [readParts, partition, Nat.ne_of_gt pos, ↓reduceIte, bytes, front, back,
    first, last, cut, List.map_take, List.map_drop]

/-- The outer option records whether the translation returned normally.
    Rejection is `some none`, never an interpreter failure. -/
def executeParts (s p : List UInt8) (hs : s.length ≤ Usize.max) (hp : p.length ≤ Usize.max) :
    Option (Option (List UInt8 × List UInt8 × List UInt8)) :=
  match Aeneas.Std.Result.match (RustRoster.admit (packedSlice s hs) (packedSlice p hp)) with
  | .ok result => some (readParts result)
  | _ => none

theorem executeParts_correct (s p : List UInt8) (hs : s.length ≤ Usize.max)
    (hp : p.length ≤ Usize.max) :
    ∃ k, executeParts s p hs hp = some (partition s p k) ∧
      ∀ j : Nat, Admits s p j ↔ k = j ∧ 0 < j := by
  have done := admit_spec (asSlice s hs) (asSlice p hp)
  simp only [bytes_asSlice] at done
  rw [executeParts, packed_eq, packed_eq]
  generalize RustRoster.admit (asSlice s hs) (asSlice p hp) = res at *
  cases res using Result.cases with
  | ret r =>
    obtain ⟨k, good, out⟩ := (spec_ok r).mp done
    exact ⟨k, by simp [out], good⟩
  | vis i k => simp at done
  | div => simp at done

end RustPilot
