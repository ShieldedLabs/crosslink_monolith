module

public import RosterSpec
public import PilotDecoded

/-!
# Two descriptions of admission from bytes

The extracted Rust project uses byte offsets and ordinary byte comparisons.
The admission specification uses finite sets of positions and whole words.
The interface is shared verbatim by both Lean projects. No Rust definitions
or assumptions about the extraction are needed for these identities.
-/

@[expose] public section
namespace PilotBridge
open RosterSpec

variable (s p : List UInt8)

theorem byte_lt (j : Nat) : Pilot.byte s j < 256 := UInt8.toNat_lt _

theorem read_succ (i width : Nat) :
    read s i (width+1) = Pilot.byte s i + 256 * read s (i+1) width := by
  by_cases hi : i < s.length
  · unfold RosterSpec.read Pilot.byte
    rw [List.drop_eq_getElem_cons hi, List.getElem?_eq_getElem hi]
    rfl
  · have h : s.length ≤ i := by omega
    simp [RosterSpec.read, List.drop_eq_nil_of_le h, List.drop_eq_nil_of_le (show s.length ≤ i + 1 by omega),
      Pilot.byte, List.getElem?_eq_none h, le]

theorem read_two (i : Nat) : read s i 2 = Pilot.u16 s i := by
  rw [read_succ, read_succ]
  simp [RosterSpec.read, le, Pilot.u16]

theorem read_four (i : Nat) : read s i 4 = Pilot.u32 s i := by
  rw [read_succ, read_succ, read_two]
  simp only [Pilot.u32, Pilot.u16, Nat.add_assoc, show 1+1 = (2 : Nat) by rfl,
    show 1+2 = (3 : Nat) by rfl]
  omega

theorem read_nonzero (i w : Nat) :
    0 < read s i w ↔ ∃ j < w, Pilot.byte s (i+j) ≠ 0 := by
  induction w generalizing i with
  | zero => simp [RosterSpec.read, le]
  | succ w ih =>
    rw [read_succ]
    constructor
    · intro h
      by_cases z : Pilot.byte s i = 0
      · obtain ⟨j, hj, nz⟩ := (ih (i+1)).mp (by omega)
        exact ⟨j+1, by omega, by rwa [show i + (j+1) = i + 1 + j by omega]⟩
      · exact ⟨0, by omega, z⟩
    · rintro ⟨(_|j), hj, nz⟩
      · simp only [Nat.add_zero] at nz
        omega
      · have hn := (ih (i+1)).mpr ⟨j, by omega, by rwa [show i + 1 + j = i + j.succ by omega]⟩
        omega

theorem read_eq (i j w : Nat) :
    read p i w = read p j w ↔ ∀ k < w, Pilot.byte p (i+k) = Pilot.byte p (j+k) := by
  induction w generalizing i j with
  | zero => simp [RosterSpec.read, le]
  | succ w ih =>
    rw [read_succ, read_succ]
    have hi := byte_lt p i
    have hj := byte_lt p j
    constructor
    · intro eq k h
      cases k with
      | zero => simp only [Nat.add_zero]; omega
      | succ k =>
        rw [show i + k.succ = i+1+k by omega, show j + k.succ = j+1+k by omega]
        exact (ih (i+1) (j+1)).mp (by omega) k (by omega)
    · intro h
      have head := h 0 (by omega)
      have tail := (ih (i+1) (j+1)).mpr (by
        intro k hk
        rw [show i+1+k = i+(k+1) by omega, show j+1+k = j+(k+1) by omega]
        exact h (k+1) (by omega))
      simp only [Nat.add_zero] at head
      rw [head, tail]

theorem read_bit (i width j r : Nat) (hj : j < width) (hr : r < 8) :
    (read s i width).testBit (8*j+r) = (Pilot.byte s (i+j)).testBit r := by
  induction j generalizing i width with
  | zero =>
    cases width with
    | zero => omega
    | succ w =>
      simp only [Nat.mul_zero, Nat.zero_add, Nat.add_zero]
      have low : read s i (w+1) % 2^8 = Pilot.byte s i := by
        rw [read_succ]
        have := byte_lt s i
        omega
      rw [← low, Nat.testBit_mod_two_pow]
      simp [hr]
  | succ j ih =>
    cases width with
    | zero => omega
    | succ w =>
      have high : read s i (w+1) >>> 8 = read s (i+1) w := by
        rw [Nat.shiftRight_eq_div_pow, read_succ]
        have := byte_lt s i
        omega
      rw [show 8*j.succ+r = 8+(8*j+r) by omega, ← Nat.testBit_shiftRight, high,
          ih (i+1) w (by omega), show i+1+j = i+j.succ by omega]

theorem precommit : (input s p).precommit = true ↔ Pilot.byte s 75 ≥ 128 := by
  change (read s 72 4).testBit (8*3+7) = true ↔ _
  rw [read_bit s 72 4 3 7 (by decide) (by decide), Nat.testBit_eq_decide_div_mod_eq,
      decide_eq_true_eq]
  change Pilot.byte s 75 / 128 % 2 = 1 ↔ _
  have := byte_lt s 75
  omega

theorem selected (i : Nat) (hi : i < 1024) :
    FlatRoster.selected (input s p) i = true ↔ Pilot.selected s i := by
  have hm : read s (78 + 4*(i/32)) 4 < 2^32 := read_lt s _ 4
  simp only [FlatRoster.selected, input, Fin.ofNat, Nat.mod_eq_of_lt hm, hi,
             decide_true, Bool.true_and, Pilot.selected]
  have e := read_bit s (78 + 4*(i/32)) 4 ((i%32)/8) (i%8) (by omega) (by omega)
  rw [show 8 * (i%32/8) + i%8 = i%32 by omega,
       show 78+4*(i/32)+(i%32/8) = 78+i/8 by omega] at e
  rw [e]

theorem stake (i : Nat) :
    ((input s p).stake i).val = Pilot.stake p i := by
  have hm : read p (52*i+48) 4 < 2^32 := read_lt p _ 4
  simp only [input, Fin.ofNat, Nat.mod_eq_of_lt hm]
  exact read_four p _

theorem keys (i j : Nat) :
    (input s p).key i = (input s p).key j ↔ Pilot.sameKey p i j :=
  read_eq p _ _ _

theorem totals :
    FlatRoster.total (input s p) = Pilot.total p (Pilot.u16 s 76) := by
  unfold FlatRoster.total Pilot.total
  rw [show (input s p).seats = Pilot.u16 s 76 from read_two s 76]
  exact Finset.sum_congr rfl fun i _ => stake s p i

theorem signed (cap : Pilot.u16 s 76 ≤ 1024) :
    FlatRoster.signed (input s p) = Pilot.signed s p (Pilot.u16 s 76) := by
  unfold FlatRoster.signed FlatRoster.signers Pilot.signed
  rw [Finset.sum_filter, show (input s p).seats = Pilot.u16 s 76 from read_two s 76]
  apply Finset.sum_congr rfl
  intro i hi
  have small : i < 1024 := (Finset.mem_range.mp hi).trans_le cap
  simp only [selected s p i small, stake]

theorem count (cap : Pilot.u16 s 76 ≤ 1024) :
    (FlatRoster.signers (input s p)).card = Pilot.count s (Pilot.u16 s 76) := by
  unfold FlatRoster.signers Pilot.count
  rw [Finset.card_filter, show (input s p).seats = Pilot.u16 s 76 from read_two s 76]
  apply Finset.sum_congr rfl
  intro i hi
  have small : i < 1024 := (Finset.mem_range.mp hi).trans_le cap
  simp only [selected s p i small]

/-- Agreement on every statement and proof buffer, including truncated rows,
    surplus statement bytes, sparse bitmaps and invalid quorum. The consumed
    prefix is part of the result. The untouched tail still needs verification. -/
theorem admits_iff (used : Nat) :
    Pilot.Admits s p used ↔ RosterSpec.Admits s p used := by
  have seats : (input s p).seats = Pilot.u16 s 76 := read_two s 76
  have height : 0 < (input s p).height ↔ ∃ j < 8, Pilot.byte s (64+j) ≠ 0 :=
    read_nonzero s _ _
  constructor
  · rintro ⟨ls, lp, h, pc, pos, cap, bits, stakes, unique, quorum, size, fits⟩
    refine ⟨ls, lp, ⟨by rwa [seats], by rwa [seats], (precommit s p).mpr pc,
      height.mpr h, ?_, ?_, ?_, ?_⟩, ?_, fits⟩
    · intro i hi
      have small : i < 1024 := of_decide_eq_true (Bool.and_eq_true_iff.mp hi).1
      exact lt_of_not_ge fun ge =>
        bits i (seats ▸ ge) small ((selected s p i small).mp hi)
    · intro i hi
      rw [stake]
      exact Nat.pos_of_ne_zero (stakes i (seats ▸ hi))
    · intro i hi j hj eq
      have e := (keys s p i j).mp eq
      rcases lt_trichotomy i j with lt | same | gt
      · exact False.elim (unique j (seats ▸ hj) i lt ((keys s p j i).mp eq.symm))
      · exact same
      · exact False.elim (unique i (seats ▸ hi) j gt e)
    · rw [totals, signed s p cap]
      exact quorum
    · rw [seats, count s p cap]
      exact size
  · rintro ⟨ls, lp, valid, size, fits⟩
    have cap := seats ▸ valid.cap
    refine ⟨ls, lp, height.mp valid.nonGenesis, (precommit s p).mp valid.precommit,
      by rw [← seats]; exact valid.positive, cap, ?_, ?_, ?_, ?_, ?_, fits⟩
    · intro i outside small bit
      have hi := valid.inRange i ((selected s p i small).mpr bit)
      omega
    · intro i hi
      rw [← stake s p i]
      exact Nat.ne_of_gt (valid.stakePos i (by omega))
    · intro i hi j hj eq
      have := valid.unique i (by omega) j (by omega) ((keys s p i j).mpr eq)
      omega
    · rw [← totals s p, ← signed s p cap]
      exact valid.strict
    · rw [← count s p cap, ← seats]
      exact size

end PilotBridge
