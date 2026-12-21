module

public import RecDestinations

/-!
# From the eighteen physical columns to a single keyed compression

The row contains four packed chaining lanes, eight message lanes, two
control lanes and four output lanes. Only injectivity on 64-bit words
is needed from the embedding into the challenge field. The gate premise
requires all 336 carries and all word equations of the BLAKE3 call.
-/

@[expose] public section
namespace RecursiveV3.Physical
open FatPointer.Blake3 FatPointer.MergeAuth FatPointer.Wiring Destinations

def word {n : Nat} (v : Vector Word n) (j : Nat) := (v[j]?.getD 0).toNat
def pair {n : Nat} (v : Vector Word n) (j : Nat) := word v (2*j) + 2^32 * word v (2*j+1)

theorem low {n : Nat} (v : Vector Word n) (i : Nat) : word v i < 2^32 :=
  (v[i]?.getD 0).isLt

theorem bound {n : Nat} (v : Vector Word n) (j : Nat) : pair v j < 2^64 := by
  unfold pair
  have lo := low v (2*j)
  have hi := low v (2*j+1)
  omega

theorem pair_eq {n : Nat} {v w : Vector Word n} (even : n % 2 = 0)
    (h : ∀ j, j < n/2 → pair v j = pair w j) : v = w := by
  apply Vector.ext
  intro i hi
  have same := h (i/2) (by omega)
  unfold pair at same
  have lo := low v (2*(i/2))
  have ro := low w (2*(i/2))
  have hw : word v i = word w i := by
    rcases (show i = 2*(i/2) ∨ i = 2*(i/2)+1 by omega) with hl | hr
    · rw [hl]; omega
    · rw [hr]; omega
  apply BitVec.eq_of_toNat_eq
  simpa only [word, getElem?_pos v i hi, getElem?_pos w i hi, Option.getD_some] using hw

structure Call where
  input : Block
  carries : List Word
  result : Digest

def Enabled (x : Call) : Prop :=
  x.carries.length = 336 ∧ ∀ w ∈ FatPointer.Blake3.wires x.input x.carries x.result, w.holds

theorem enabled_iff (x : Call) : Enabled x ↔ valid x.input x.carries x.result :=
  (FatPointer.Blake3.wires_iff ..).trans (valid_iff ..).symm

variable {K : Type} [Field K] {n : Nat} (b : Circuit.Basis K)
  (t : Fin n → Call) (r : Fin n → Rule K n)

/-- The field can have positive characteristic. This condition concerns
the bit encoding of a base word, not casting a natural into the field. -/
def Faithful : Prop :=
  ∀ x y : Nat, x < 2^64 → y < 2^64 → b.embed x = b.embed y → x = y

def packed (v : Digest) (j : Lane) := b.embed (pair v j.val)

def cell (input : Block) (out : Digest) (c : Col) : Nat :=
  if c.val < 4 then pair input.key c.val
  else if c.val < 12 then pair input.message (c.val-4)
  else if c.val < 14 then pair input.control (c.val-12)
  else pair out (c.val-14)

def trace (i : Fin n) (c : Col) : K :=
  b.embed (cell (t i).input (t i).result c)

/-- Gate equations are checked separately from the eighteen-column links. -/
structure Valid : Prop where
  faithful : Faithful b
  gates : ∀ i, Enabled (t i)
  links : Holds r (trace b t)

def Located (i : Fin n) (kind : Kind K n) (first last : Bool) : Prop :=
  (r i).kind = kind ∧ (r i).control = b.embed (64 + 2^32 * Layout.flags first last)

variable {b t r}

theorem digest_eq (h : Faithful b) {v w : Digest}
    (same : ∀ j, packed b v j = packed b w j) : v = w := by
  apply pair_eq (by decide)
  intro j hi
  exact h _ _ (bound v j) (bound w j) (same ⟨j,hi⟩)

theorem result (b : Circuit.Basis K) (t : Fin n → Call) (i : Fin n) (j : Lane) :
    trace b t i (FatPointer.Wiring.output j) = packed b (t i).result j := by
  simp [trace, cell, FatPointer.Wiring.output, packed, show ¬ 14+j.val < 12 by omega, show ¬ 14+j.val < 4 by omega]

theorem root (ok : Valid b t r) (i : Fin n) (d : Digest)
    (h : (r i).root = some (packed b d)) : (t i).result = d := by
  apply digest_eq ok.faithful
  intro j
  rw [← result]
  exact ok.links i (FatPointer.Wiring.output j) (.fixed (packed b d j)) (by rw [Destinations.finish, h]; rfl)

theorem read_message (ok : Valid b t r) {i : Fin n} {kind : Kind K n}
    {first last : Bool} (atRow : Located b r i kind first last)
    (j : Fin 8) (src : Source K n) (h : message kind j = some src) :
    b.embed (pair (t i).input.message j.val) = value (trace b t) src := by
  have row := ok.links i ⟨4+j.val, by omega⟩ src (by rw [data, atRow.1]; exact h)
  simpa [trace, cell, show 4+j.val < 12 by omega, show ¬ 4+j.val < 4 by omega] using row

theorem key (ok : Valid b t r) {i : Fin n} {kind : Kind K n} {first last : Bool}
    (atRow : Located b r i kind first last) (d : Digest)
    (h : ∀ j, value (trace b t) (cv kind j) = packed b d j) : (t i).input.key = d := by
  apply digest_eq ok.faithful
  intro j
  have row := ok.links i ⟨j.val, by omega⟩ (cv kind j) (by rw [start, atRow.1])
  exact (show packed b (t i).input.key j = value (trace b t) (cv kind j) from
    by simpa [packed, trace, cell, j.isLt] using row).trans (h j)

theorem controls (ok : Valid b t r) {i : Fin n} {kind : Kind K n} {first last : Bool}
    (atRow : Located b r i kind first last) (d : Digest) (msg : FatPointer.MergeAuth.Message) :
    (t i).input.control = (block d first last msg).control := by
  have a := ok.links i 12 _ (constants (r i)).1
  have z := ok.links i 13 _ (constants (r i)).2
  change b.embed (pair (t i).input.control 0) = 0 at a
  change b.embed (pair (t i).input.control 1) = (r i).control at z
  rw [atRow.2] at z
  apply pair_eq (by decide)
  intro j hj
  apply ok.faithful _ _ (bound ..) (bound ..)
  rcases (show j = 0 ∨ j = 1 by omega) with rfl | rfl
  · exact a.trans b.zero.symm
  · cases first <;> cases last <;> exact z

theorem compression (ok : Valid b t r) {i : Fin n} {kind : Kind K n} {first last : Bool}
    (atRow : Located b r i kind first last) (d : Digest)
    (h : ∀ j, value (trace b t) (cv kind j) = packed b d j) :
    valid (block d first last (t i).input.message) (t i).carries (t i).result := by
  have same : (t i).input = block d first last (t i).input.message := by
    have hk := key ok atRow d h
    have hc := controls ok atRow d (t i).input.message
    exact congrArg₂ (fun digest ctl => Block.mk digest (t i).input.message ctl) hk hc
  exact same ▸ (enabled_iff (t i)).mp (ok.gates i)

end RecursiveV3.Physical
