module

public import Mathlib.Basic.ExistsUnique

/-!
Byte layout and verification addresses for SLINCS-128[BLAKE3], revision
2026-12-10-r2. The [normative tables](https://github.com/ShieldedLabs/blincs-paper/blob/9823330ce6b0c512a507ab623e3b73f7960134cb/BLINCS_SPEC.tex#L156-L197)
define counter fields. The signature layout is at lines 367–394 of the same
specification. This module covers just the domains used during verification.
-/

@[expose] public section
namespace SignatureSpec

abbrev Bytes (n : Nat) := { bs : List UInt8 // bs.length = n }
abbrev Node := Bytes 16
abbrev Signature := Bytes 6656
abbrev Slot := Fin (2 ^ 30)
abbrev Layer := Fin 3

/-- Half-open slice. Each caller proves that the whole field is present. -/
def field {n : Nat} (source : Bytes n) (pos len : Nat) (h : pos + len ≤ n) : Bytes len :=
  ⟨(source.val.drop pos).take len, by
    apply List.length_take_of_le
    rw [List.length_drop, source.property]
    omega⟩

def join {m n : Nat} (a : Bytes m) (b : Bytes n) : Bytes (m + n) :=
  ⟨a.val ++ b.val, by rw [List.length_append, a.property, b.property]⟩

def publicSeed (key : Bytes 48) := field key 0 32 (by decide)
def publicRoot (key : Bytes 48) := field key 32 16 (by decide)
def salt (sig : Signature) := field sig 0 32 (by decide)

def height (layer : Layer) : Nat := if layer.val = 2 then 14 else 8

theorem height_bounds (layer : Layer) : 8 ≤ height layer ∧ height layer ≤ 14 := by
  unfold height
  split <;> decide

/-- Every field after the salt occupies one 16-byte slot. In a FORS tree
    slot 0 is the disclosed value and slots 1–11 are siblings. In each
    hypertree layer slots 0–63 are chain elements, followed by siblings. -/
inductive Piece where
  | fors (tree : Fin 16) (part : Fin 12)
  | ht (layer : Layer) (part : Fin (64 + height layer))

namespace Piece

def ordinal : Piece → Nat
  | .fors tree part => 12 * tree.val + part.val
  | .ht layer part => 192 + 72 * layer.val + part.val

def offset (p : Piece) : Nat := 32 + 16 * p.ordinal

theorem bounds (p : Piece) : 32 ≤ p.offset ∧ p.offset + 16 ≤ 6656 := by
  cases p with
  | fors i j => simp only [offset, ordinal]; omega
  | ht l j =>
    have := height_bounds l
    simp only [offset, ordinal]
    omega

def read (sig : Signature) (p : Piece) : Node := field sig p.offset 16 p.bounds.2

theorem ordinal_injective : Function.Injective ordinal := by
  intro a b h
  cases a with
  | fors i j =>
    cases b with
    | fors k m =>
      simp only [ordinal] at h
      rw [show i = k by omega, show j = m by omega]
    | ht l m => simp only [ordinal] at h; omega
  | ht l i =>
    cases b with
    | fors k m => simp only [ordinal] at h; omega
    | ht l' j =>
      simp only [ordinal] at h
      have hi := i.isLt
      have hj := j.isLt
      have same : l = l' := by
        apply Fin.ext
        unfold height at hi hj
        split at hi <;> split at hj <;> omega
      subst l'
      rw [show i = j by omega]

private theorem covers (n : Nat) (hn : n < 414) : ∃ p : Piece, p.ordinal = n := by
  by_cases hf : n < 192
  · exact ⟨.fors ⟨n / 12, by omega⟩ ⟨n % 12, by omega⟩, by simp only [ordinal]; omega⟩
  by_cases h₀ : n < 264
  · exact ⟨.ht 0 ⟨n - 192, by change n - 192 < 72; omega⟩,
      by change 192 + (n - 192) = n; omega⟩
  by_cases h₁ : n < 336
  · exact ⟨.ht 1 ⟨n - 264, by change n - 264 < 72; omega⟩,
      by change 264 + (n - 264) = n; omega⟩
  exact ⟨.ht 2 ⟨n - 336, by change n - 336 < 78; omega⟩,
    by change 336 + (n - 336) = n; omega⟩

/-- Every byte between the salt and the end of the signature belongs to
    exactly one field, at a unique position in that field. -/
theorem wire_exact (b : Nat) (lo : 32 ≤ b) (hi : b < 6656) :
    ∃! x : Piece × Fin 16, x.1.offset + x.2.val = b := by
  obtain ⟨p, hp⟩ := covers ((b - 32) / 16) (by omega)
  let j : Fin 16 := ⟨(b - 32) % 16, by omega⟩
  have h : p.offset + j.val = b := by simp only [offset, hp, j]; omega
  refine ⟨(p, j), h, ?_⟩
  rintro ⟨q, k⟩ hk
  change q.offset + k.val = b at hk
  unfold offset at h hk
  exact Prod.ext (ordinal_injective (by omega : q.ordinal = p.ordinal)) (by omega : k = j)

end Piece

/-- The three indices remove 8, 8 and 14 low bits from the slot in turn. -/
def leafAt (j : Slot) (l : Layer) : Fin (2 ^ height l) :=
  ⟨j.val / 2 ^ (8 * l.val) % 2 ^ height l, Nat.mod_lt _ (Nat.two_pow_pos _)⟩

def treeAt (j : Slot) (l : Layer) : Fin (2 ^ 22) :=
  ⟨j.val / 2 ^ (8 * l.val + height l), by
    have h : 8 ≤ 8 * l.val + height l := by have := height_bounds l; omega
    have : 256 ≤ 2 ^ (8 * l.val + height l) := Nat.pow_le_pow_right (by decide : 0 < 2) h
    rw [Nat.div_lt_iff_lt_mul (Nat.two_pow_pos _)]
    omega⟩

theorem address_split (j : Slot) (l : Layer) :
    (leafAt j l).val + 2 ^ height l * (treeAt j l).val = j.val / 2 ^ (8 * l.val) := by
  simp only [treeAt, leafAt, Nat.pow_add, ← Nat.div_div_eq_div_mul, Nat.mod_add_div]

theorem tree_limits (j : Slot) :
    (treeAt j 0).val < 2 ^ 22 ∧ (treeAt j 1).val < 2 ^ 14 ∧ (treeAt j 2).val = 0 := by
  change j.val / 256 < 2 ^ 22 ∧ j.val / 65536 < 2 ^ 14 ∧ j.val / 1073741824 = 0
  omega

/-- At path step `k`, the parent at height `k+1` is selected by the
    remaining high bits. Its type limits it to that height's actual width. -/
def parentIndex {h : Nat} (leaf : Fin (2 ^ h)) (k : Fin h) : Fin (2 ^ (h - (k.val + 1))) :=
  ⟨leaf.val / 2 ^ (k.val + 1), by
    rw [Nat.div_lt_iff_lt_mul (Nat.two_pow_pos _), Nat.pow_sub_mul_pow 2 k.isLt]
    exact leaf.isLt⟩

/-- Each path step splits the current index into its parent and its
    low bit, which determines sibling order. -/
theorem parent_split {h : Nat} (leaf : Fin (2 ^ h)) (k : Fin h) :
    leaf.val / 2 ^ k.val = 2 * (parentIndex leaf k).val +
      if leaf.val.testBit k.val then 1 else 0 := by
  simp only [parentIndex, Nat.pow_succ, ← Nat.div_div_eq_div_mul,
    Nat.testBit_eq_decide_div_mod_eq, decide_eq_true_eq]
  split <;> omega

/-- Payload fields have their encoded widths. The path and layer functions
    further restrict node indices to the tree geometry at each call. -/
inductive Address where
  | kMsg
  | hMsgFin
  | forsLeaf (j : Slot) (i : Fin 16) (g : Fin 2048)
  | forsNode (j : Slot) (i h : Fin 16) (u : Fin 2048)
  | forsQuad (j : Slot) (level : Fin 2) (q : Fin 4)
  | chain (l : Layer) (tree : Fin (2 ^ 22)) (leaf : Fin (2 ^ 14)) (c : Fin 64) (step : Fin 4)
  | wotsQuad (l : Layer) (tree : Fin (2 ^ 22)) (leaf : Fin (2 ^ 14)) (level : Fin 3) (q : Fin 16)
  | htNode (l : Layer) (tree : Fin (2 ^ 22)) (h : Fin 16) (u : Fin (2 ^ 14))

namespace Address

def tag : Address → Nat
  | .kMsg => 1
  | .hMsgFin => 2
  | .forsLeaf .. => 5
  | .forsNode .. => 6
  | .forsQuad .. => 7
  | .chain .. => 9
  | .wotsQuad .. => 10
  | .htNode .. => 11

def payload : Address → Nat
  | .kMsg | .hMsgFin => 0
  | .forsLeaf j i g => j.val * 2^15 + i.val * 2^11 + g.val
  | .forsNode j i h u => j.val * 2^19 + i.val * 2^15 + h.val * 2^11 + u.val
  | .forsQuad j level q => j.val * 2^4 + level.val * 2^2 + q.val
  | .chain l tree leaf c step =>
    l.val * 2^44 + tree.val * 2^22 + leaf.val * 2^8 + c.val * 2^2 + step.val
  | .wotsQuad l tree leaf level q =>
    l.val * 2^42 + tree.val * 2^20 + leaf.val * 2^6 + level.val * 2^4 + q.val
  | .htNode l tree h u => l.val * 2^40 + tree.val * 2^18 + h.val * 2^14 + u.val

def counter (a : Address) := a.tag * 2 ^ 54 + a.payload

theorem payload_bound (a : Address) : a.payload < 2 ^ 54 := by
  cases a <;> simp only [payload] <;> omega

theorem counter_bounds (a : Address) :
    2 ^ 54 ≤ a.counter ∧ a.counter < 2 ^ 58 ∧ 64 * a.counter + 32 < 2 ^ 64 := by
  have ht : 1 ≤ a.tag ∧ a.tag ≤ 11 := by cases a <;> simp only [tag] <;> decide
  have := payload_bound a
  unfold counter
  omega

theorem counter_tag (a : Address) : a.counter / 2 ^ 54 = a.tag := by
  have := payload_bound a
  unfold counter
  omega

private theorem pack (high low width : Nat) (h : low < 2 ^ width) :
    (high <<< width) ||| low = high * 2 ^ width + low := by
  apply Nat.eq_of_testBit_eq
  intro bit
  rw [Nat.testBit_or, Nat.testBit_shiftLeft, Nat.mul_comm, Nat.testBit_two_pow_mul_add _ h]
  by_cases small : bit < width
  · simp [small, Nat.not_le_of_lt small]
  · have ge := Nat.le_of_not_lt small
    have noBit := Nat.testBit_lt_two_pow (Nat.lt_of_lt_of_le h (Nat.pow_le_pow_right (by decide) ge))
    simp [small, ge, noBit]

/-- The addition-based packing is exactly the bitwise layout of the
    verification domains in the normative counter table. -/
theorem counter_bits (a : Address) : a.counter = (a.tag <<< 54) ||| (match a with
    | .kMsg | .hMsgFin => 0
    | .forsLeaf j i g => (j.val <<< 15) ||| ((i.val <<< 11) ||| g.val)
    | .forsNode j i h u => (j.val <<< 19) ||| ((i.val <<< 15) ||| ((h.val <<< 11) ||| u.val))
    | .forsQuad j l q => (j.val <<< 4) ||| ((l.val <<< 2) ||| q.val)
    | .chain l t g c s =>
      (l.val <<< 44) ||| ((t.val <<< 22) ||| ((g.val <<< 8) ||| ((c.val <<< 2) ||| s.val)))
    | .wotsQuad l t g lvl q =>
      (l.val <<< 42) ||| ((t.val <<< 20) ||| ((g.val <<< 6) ||| ((lvl.val <<< 4) ||| q.val)))
    | .htNode l t h u => (l.val <<< 40) ||| ((t.val <<< 18) ||| ((h.val <<< 14) ||| u.val))) := by
  cases a <;> simp (disch := omega) only [counter, payload, pack, Nat.add_assoc]

/-- Equal counters in the verification domains recover all their fields. -/
theorem counter_injective : Function.Injective counter := by
  intro a b h
  have ht : a.tag = b.tag := by rw [← counter_tag a, h, counter_tag]
  have hp : a.payload = b.payload := by unfold counter at h; omega
  cases a <;> cases b <;> simp [tag] at ht
  all_goals simp only [payload] at hp
  all_goals simp [Fin.ext_iff] <;> omega

end Address
end SignatureSpec
