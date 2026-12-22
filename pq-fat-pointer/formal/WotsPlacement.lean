module

public import Mathlib.Data.Nat.Choose.Basic

/-!
# A declarative check for the BLINCS-128 WOTS-MT step counts

See the [WOTS-MT specification](https://github.com/ShieldedLabs/blincs-paper/blob/9823330ce6b0c512a507ab623e3b73f7960134cb/BLINCS_SPEC.tex#L290-L325).
A candidate gives the verifier's remaining number of steps on each chain.
Check it using increasing positions and binomial sums. This specification
contains no search for positions and imports no signature implementation.
-/

@[expose] public section
namespace WotsPlacement

/-- Each byte contributes its value at its little-endian weight. -/
def readWord (bs : List UInt8) : Nat :=
  (bs.zipIdx.map fun e => e.1.toNat * 256 ^ e.2).sum

/-- Four fields of a 16-byte node, including the 35-bit field that straddles
the boundary between the two little-endian words. Only the low 35 bits
of the combined shift enter that field. -/
def fields (bs : List UInt8) : Nat × Nat × Nat × Nat :=
  let lo := readWord (bs.take 8)
  let hi := readWord (bs.drop 8)
  (lo % 2^57, ((lo >>> 57) ||| (hi <<< 7)) % 2^35,
   (hi >>> 28) % 2^24, (hi >>> 52) % 2^12)

/-- Zero-based positions in the current sequence, in increasing order. -/
def positions (d : Nat) (xs : List Nat) : List Nat :=
  (xs.zipIdx.filter (fun e => e.1 == d)).map Prod.snd

/-- For sorted positions p₀,…,pₖ₋₁, sum choose(pⱼ,j+1). -/
def value (ps : List Nat) : Nat :=
  (ps.zipIdx.map fun e => Nat.choose e.1 (e.2 + 1)).sum

/-- Keep the chain order after deleting the just-assigned digit. -/
def removeDigit (d : Nat) (xs : List Nat) : List Nat := xs.filter (· != d)

def stage (xs : List Nat) (d n k field : Nat) : Prop :=
  xs.length = n ∧ (positions d xs).length = k ∧ value (positions d xs) = field

/-- Validate the whole assignment without invoking the greedy decoder.
The final equality requires all six leftover chains to use four steps. -/
def Matches (bs : List UInt8) (ds : List Nat) : Prop :=
  let (r₀, r₁, r₂, r₃) := fields bs
  let b := removeDigit 0 ds
  let c := removeDigit 1 b
  let e := removeDigit 2 c
  bs.length = 16 ∧ stage ds 0 64 23 r₀ ∧ stage b 1 41 14 r₁ ∧
    stage c 2 27 12 r₂ ∧ stage e 3 15 9 r₃ ∧ removeDigit 3 e = List.replicate 6 4

instance decideMatches (bs : List UInt8) (ds : List Nat) : Decidable (Matches bs ds) := by
  simp only [Matches, stage]
  infer_instance

/-- Executable form of the equations for comparison with test vectors. -/
def check (bs : List UInt8) (ds : List Nat) : Bool := decide (Matches bs ds)

theorem check_iff (bs : List UInt8) (ds : List Nat) :
    check bs ds = true ↔ Matches bs ds := by
  unfold check
  exact decide_eq_true_iff

end WotsPlacement
