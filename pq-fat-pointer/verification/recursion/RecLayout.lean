module

/-!
# Arithmetic shared by the recursive circuit and the extracted Rust fragment

All indices are local to one tree. Its leaf calls precede the internal
calls. The block number in a full leaf includes its omitted zero blocks.
-/

@[expose] public section
namespace RecursiveV3.Layout

def skip (width used : Nat) := (width - used) / 8
def blocks (width used : Nat) := width / 8 - skip width used
def leading (width used : Nat) := (width - used) % 8

/-- Chunk start, keyed hash, and, only on the final block, end and root. -/
def flags (first last : Bool) : Nat := (if first then 17 else 16) + (if last then 10 else 0)

def leafTag (width j : Nat) := flags (j == 0) (j+1 == width/8)

def control (i leaves stride omitted : Nat) : Bool × Bool × Nat :=
  if i < leaves then
    let j := i % stride
    (j == 0, j+1 == stride, flags (j+omitted == 0) (j+1 == stride))
  else (true, true, flags true true)

def sibling (side j : Nat) := 4 + 4*side + j
def cell (first j : Nat) := (first + j/8, 4 + j%8)

theorem shape {width used : Nat} (w : width = 48 ∨ width = 64)
    (lo : 0 < used) (hi : used ≤ width) :
    0 < blocks width used ∧ blocks width used ≤ 8 ∧
    blocks width used + skip width used = width/8 ∧
    8 * blocks width used = leading width used + used := by
  unfold blocks skip leading
  omega

/-- The physical call tagged by the constraint writer is the same
logical block that the witness builder compressed, even after skipping. -/
theorem control_leaf {i leaves width used : Nat} (leaf : i < leaves)
    (w : width = 48 ∨ width = 64) (lo : 0 < used) (hi : used ≤ width) :
    let stride := blocks width used
    let k := skip width used
    (control i leaves stride k).2.2 = leafTag width (i % stride + k) := by
  obtain ⟨_, _, h, _⟩ := shape w lo hi
  simp only [control, ite_eq_left leaf, leafTag]
  have eq : ((i % blocks width used + 1) == blocks width used) =
      ((i % blocks width used + skip width used + 1) == width / 8) := by
    apply Bool.eq_iff_iff.mpr
    simp only [beq_iff_eq]
    omega
  rw [eq]

theorem location {j stride : Nat} (first : Nat) (hj : j < 8*stride) :
    first ≤ (cell first j).1 ∧ (cell first j).1 < first + stride ∧
    4 ≤ (cell first j).2 ∧ (cell first j).2 < 12 ∧
    8 * ((cell first j).1-first) + ((cell first j).2-4) = j := by
  unfold cell
  dsimp
  omega

theorem distinct (first a b : Nat) (h : cell first a = cell first b) : a = b := by
  simp [cell] at h
  omega

end RecursiveV3.Layout
