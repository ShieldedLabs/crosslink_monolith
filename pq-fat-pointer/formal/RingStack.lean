module

public import RingMap
public import HashStack

@[expose] public section

/-! Identify the true ring-switch target with a weighted sum of
    64-bit words in the physical WHIR stack. -/
namespace FatPointer.HashRounds.RingStack
open FieldWires RingMap Wiring
variable {K : Type} [Field K] {b k h g : ℕ}

theorem bit_at (a : Bits) (i : Fin (2^8)) (j : Fin 64) :
    Layer.padded (inject a : BitIndex → K) i j = embed (readBit a (i.val * 64 + j.val)) := by
  by_cases hi : 186 ≤ i.val
  · rw [Layout.padded_ge _ _ _ hi, readBit, dite_eq_right (by omega)]
    simp [embed]
  let z : BitIndex := ⟨i.val * 64 + j.val, by omega⟩
  have eq : finProdFinEquiv (i, j) = Fin.castAdd 4480 z := by
    ext
    simp [finProdFinEquiv, z, Nat.add_comm, Nat.mul_comm]
  rw [Layer.padded, eq, Fin.append_left, readBit, dite_eq_left (by omega)]
  rfl

abbrev Addr (b h : ℕ) := Fin (2^h) × Fin (2^b) × Fin (2^6)

def address (b h : ℕ) : Addr b h ≃ Fin (2^(6+(b+h))) :=
  (Equiv.prodAssoc _ _ _).symm.trans
    ((Equiv.prodCongr (Layout.index b h) (Equiv.refl _)).trans (Layout.index 6 (b+h)))

theorem address_val (i : Fin (2^h)) (c : Fin (2^b)) (w : Fin (2^6)) :
    (address b h (i,c,w)).val = (i.val * 2^b + c.val) * 2^6 + w.val := by
  change (Layout.index 6 (b+h) (Layout.index b h (i,c), w)).val = _
  rw [Layout.index_val, Layout.index_val]

/-- `i` selects the strip and group, `c` is a call within the group,
    `w` is a word within the strip. Both padding regions read as zero. -/
def raw (hg : g ≤ 2^k) (a : Fin (2^(b+k)) → Bits) (loc : Addr b h) (j : Fin 64) : Bool :=
  let (i,c,w) := loc
  if hi : i.val < 3*g then
    let p := finProdFinEquiv.symm (⟨i.val, hi⟩ : Fin (3*g))
    let call := Layout.index b k (Fin.castLE hg p.2, c)
    readBit (a call) ((p.1.val * 64 + w.val) * 64 + j.val)
  else false

theorem raw_eq (hg : g ≤ 2^k) (a : Fin (2^(b+k)) → Bits)
    (i : Fin (2^h)) (c : Fin (2^b)) (w : Fin (2^6)) (j : Fin 64) :
    Layout.cell hg (fun u => inject (a u) : Layout.Rows K b k) i c w j =
      embed (raw hg a (i,c,w) j) := by
  unfold Layout.cell Layout.place raw
  dsimp only
  split
  · rw [bit_at, Layout.index_val]
    rfl
  · simp [embed]

def stack (hg : g ≤ 2^k) (h : ℕ) (a : Fin (2^(b+k)) → Bits)
    (i : Fin (2^(6+(b+h)))) : Fin 64 → Bool :=
  raw hg a ((address b h).symm i)

def point (b k : ℕ) (t : Fin (b+k) → K) (r : Fin 8 → K) (u : Fin h → K) :=
  Fin.append (fun i : Fin 6 => r (Fin.castAdd 2 i))
    (Fin.append (fun i : Fin b => t (Fin.castAdd k i)) u)

theorem slices_eq (hg : g ≤ 2^k) (a : Fin (2^(b+k)) → Bits)
    (t : Fin (b+k) → K) (r : Fin 8 → K) (u : Fin h → K) :
    Packing.physical (Stack.data hg h a t r) u =
      fun j => ∑ i, if stack hg h a i j then eqWeight (List.ofFn (point b k t r u)) i.val else 0 := by
  funext j
  rw [Stack.data, Layout.physical_slice, ← Equiv.sum_comp (address b h), Fintype.sum_prod_type]
  simp only [Fintype.sum_prod_type, stack, Equiv.symm_apply_apply, point, address_val,
    List.ofFn_fin_append, raw_eq, embed, mul_ite, mul_one, mul_zero]

theorem dense_target [CharP K 2] (x : K) (fixed : frob 64 x = x)
    (hg : g ≤ 2^k) (a : Fin (2^(b+k)) → Bits) (t : Fin (b+k) → K)
    (r : Fin 8 → K) (u : Fin h → K) (f z : Random K) :
    target x (Packing.physical (Stack.data hg h a t r) u) f z =
      ∑ i, phi f z (eqWeight (List.ofFn (point b k t r u)) i.val) * pack x (stack hg h a i) := by
  rw [slices_eq]
  exact packed_target x fixed (stack hg h a) _ f z

end FatPointer.HashRounds.RingStack
