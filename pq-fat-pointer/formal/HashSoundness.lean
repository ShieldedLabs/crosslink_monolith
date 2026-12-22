module

public import HashProtocol

@[expose] public section

/-! Soundness of the interactive arithmetic reduction for a fixed BLAKE3
    bit table. The verifier has exact access to the final 64 slices.
    This file does not model Fiat–Shamir or a commitment scheme. -/
namespace FatPointer.HashRounds.Soundness
open Protocol

variable {K : Type} [Field K] {d : ℕ}

/-- The three terminal gate coordinates are fixed before the memory query.
    The limb values can depend on the memory query. The eight messages for
    the word layer may additionally depend on the batching challenge. -/
structure GateReply (K : Type) where
  sent : Triple K
  limbs : (Fin 4 → K) → K × K
  words : (Fin 4 → K) → K → Plan K (K × K) 8

structure Layers (K : Type) where
  gates : Plan K (K × K) 14
  reply : (Fin 14 → K) → GateReply K

structure Replies (K : Type) (d : ℕ) where
  messages : Plan K (Message K) d
  layers : (Fin d → K) → Layers K

def tuple (u : Triple K) (l h : K) : Fin 5 → K := ![u.x, u.y, u.z, l, h]

theorem claim_tuple (v c b : K) (u : Triple K) (l h : K) :
    Layer.claim v c b u l h = v * c + Binding.weighted (tuple u l h) b := by
  simp [Layer.claim, Binding.weighted, tuple, Fin.sum_univ_succ]
  ring

theorem tuple_ne (u v : Triple K) (l h x y : K) (wrong : Layer.term u ≠ Layer.term v) :
    tuple u l h ≠ tuple v x y := by
  intro eq
  have hx : u.x = v.x := congrFun eq 0
  have hy : u.y = v.y := congrFun eq 1
  have hz : u.z = v.z := congrFun eq 2
  apply wrong
  rw [Layer.term, Layer.term, hx, hy, hz]

variable [Fintype K] [DecidableEq K]

/-- Exact terminal authentication of the witness slices at the sampled
    point. There is no error charged to this separate assumption. -/
def authenticate (c x : BitIndex → K) : Close K 8 :=
  fun r u => if u = Layer.checkSlices c r (Layer.slices x r) then 1 else 0

theorem words_bound (two : (1 : K) + 1 = 0) (c x : BitIndex → K) (p : Plan K (K × K) 8)
    (claim : K) : Bound (Fintype.card K) (Fintype.card K ^ 8) 16
      (gkr p claim (authenticate c x)) (claim ≠ Layer.dot c x) := by
  rw [← Layer.sum_words, ← Nat.mul_one (Fintype.card K ^ 8)]
  apply gkr_bound two (Layer.words c x) p claim (authenticate c x) 1 0
  intro t v
  rw [authenticate, ← Layer.read_words two, ← Layer.sum_words, Layer.read_last two]
  constructor
  · split <;> simp
  · intro bad
    simp [bad]

def wordPaths (w : Gate → K) (x : BitIndex → K) (v gen : K) (g : Fin 14 → K)
    (p : GateReply K) (mem : Fin 4 → K) (b : K) : ℕ :=
  let m := Layer.gateForm (FieldWires.matrix K) w g b
  let c := Layer.wiring m b (Layer.limb mem gen 0) (Layer.limb mem gen 1)
  let (l, h) := p.limbs mem
  gkr (p.words mem b) (Layer.claim v m.iv b p.sent l h) (authenticate c x)

def finalGate (w : Gate → K) (x : BitIndex → K) (v : K) (g : Fin 14 → K) :=
  Layer.last (Layer.gates w (evaluate (FieldWires.matrix K) x v)) g 0

theorem mix_bound (two : (1 : K) + 1 = 0) (w : Gate → K) (x : BitIndex → K)
    (v gen : K) (g : Fin 14 → K) (p : GateReply K) (mem : Fin 4 → K) :
    Bound (Fintype.card K) (Fintype.card K * Fintype.card K ^ 8) 20
      (∑ b, wordPaths w x v gen g p mem b)
      (Layer.term p.sent ≠ Layer.term (finalGate w x v g)) := by
  let lo := Layer.limb mem gen 0
  let hi := Layer.limb mem gen 1
  let u := tuple p.sent (p.limbs mem).1 (p.limbs mem).2
  let a := tuple (finalGate w x v g) (Layer.dot lo x) (Layer.dot hi x)
  apply uniform _ 16 (fun b => Binding.weighted u b = Binding.weighted a b) _ _ 4
  · intro wrong
    exact Binding.roots u a (tuple_ne _ _ _ _ _ _ wrong)
  · intro b
    let m := Layer.gateForm (FieldWires.matrix K) w g b
    let c := Layer.wiring m b lo hi
    have eq : Layer.dot c x = v * m.iv + Binding.weighted a b := by
      exact (Layer.wiring_claim two (FieldWires.matrix K) w g b x lo hi v).symm.trans
        (claim_tuple ..)
    have bound := words_bound two c x (p.words mem b)
      (Layer.claim v m.iv b p.sent (p.limbs mem).1 (p.limbs mem).2)
    rw [eq, claim_tuple, ne_eq, add_right_inj] at bound
    unfold wordPaths
    simp only [claim_tuple]
    exact bound

def gateStop (w : Gate → K) (x : BitIndex → K) (v gen : K) (p : Layers K) : Close K 14 :=
  fun g c => if c = Layer.term (p.reply g).sent then
    ∑ m : Fin 4 → K, ∑ b, wordPaths w x v gen g (p.reply g) m b
  else 0

def suffix (K : Type) [Fintype K] :=
  Fintype.card (Fin 4 → K) * (Fintype.card K * Fintype.card K ^ 8)

/-- The memory point costs no extra soundness error here. An incorrect
    gate product already implies distinct tuples at every memory point. -/
theorem gateStop_bound (two : (1 : K) + 1 = 0) (w : Gate → K) (x : BitIndex → K)
    (v gen : K) (p : Layers K) (g : Fin 14 → K) (c : K) :
    Bound (Fintype.card K) (suffix K) 20 (gateStop w x v gen p g c)
      (c ≠ ∑ j, Layer.term (Layer.last (Layer.gates w (evaluate (FieldWires.matrix K) x v)) g j)) := by
  rw [Fin.sum_univ_one]
  unfold gateStop
  split
  · rename_i h
    rw [h]
    have bound := mix_bound two w x v gen g (p.reply g)
    constructor
    · apply (Finset.sum_le_sum fun m _ => (bound m).all).trans
      simp [suffix]
    · intro wrong
      rw [Finset.sum_mul]
      apply (Finset.sum_le_sum fun m _ => (bound m).sound wrong).trans
      rw [Finset.sum_const, smul_eq_mul, Finset.card_univ]
      unfold suffix
      exact le_of_eq (by ring)
  · exact reject

def layerPaths (w : Gate → K) (x : BitIndex → K) (v gen : K) (p : Layers K) (c : K) :=
  gkr p.gates c (gateStop w x v gen p)

theorem layers_bound (two : (1 : K) + 1 = 0) (w : Gate → K) (x : BitIndex → K)
    (v gen : K) (p : Layers K) (c : K) :
    Bound (Fintype.card K) (Fintype.card K ^ 14 * suffix K) 48
      (layerPaths w x v gen p c) (c ≠ residual w (evaluate (FieldWires.matrix K) x v)) := by
  rw [← Layer.sum_gates]
  exact gkr_bound two _ _ _ _ _ 20 (gateStop_bound two w x v gen p)

open FieldWires

def layerStop (a : Fin (2^d) → Bits) (n : ℕ) (ρ gen : K) (p : Replies K d) : Close K d :=
  fun t => layerPaths (powers ρ) (foldBits (d := d) (fun i => inject (a i)) t)
    (activeWeight (List.ofFn t) n) gen (p.layers t)

def pointPaths (a : Fin (2^d) → Bits) (n : ℕ) (ρ gen : K) (s : Fin d → K)
    (p : Replies K d) := calls p.messages s 0 (layerStop a n ρ gen p)

theorem point_bound (two : (1 : K) + 1 = 0) (a : Fin (2^d) → Bits) (n : ℕ) (cap : n ≤ 2^d)
    (ρ gen : K) (s : Fin d → K) (p : Replies K d) :
    Bound (Fintype.card K) (Fintype.card K ^ d * (Fintype.card K ^ 14 * suffix K)) (2*d+48)
      (pointPaths a n ρ gen s p) (0 ≠ Binding.actual (table a n) ρ s) := by
  apply calls_bound two ρ (table a n) (Binding.table_outputs two a n) p.messages s 0
    (layerStop a n ρ gen p) _ 48
  intro t c
  rw [projection two n cap (table a n) (fun i => inject (a i)) t (matrix K) (fun _ => rfl)]
  exact layers_bound two _ _ _ gen (p.layers t) c

abbrev Strategy (K : Type) (d : ℕ) := K → (Fin d → K) → Replies K d

/-- Count accepting challenge sequences. A plan can depend on all earlier
    challenges. The bit table is fixed before any challenge is sampled. -/
def count (a : Fin (2^d) → Bits) (n : ℕ) (gen : K) (p : Strategy K d) :=
  ∑ z : K × (Fin d → K), pointPaths a n z.1 gen z.2 (p z.1 z.2)

theorem prefix_bound (two : (1 : K) + 1 = 0) (a : Table K d) (bad : ∃ i, ¬ Binding.satisfied (a i)) :
    (Finset.univ.filter fun z : K × (Fin d → K) => 0 = Binding.actual a z.1 z.2).card *
      Fintype.card K ≤ (11007 + d) * Fintype.card (K × (Fin d → K)) := by
  have h := Binding.batching two a bad
  rw [Fintype.card_prod, Finset.card_filter, Fintype.sum_prod_type]
  simpa only [eq_comm (a := (0 : K)), Finset.card_filter] using h

open Blake3

/-- With independent uniform field challenges and exact final slices,
    the acceptance probability for an invalid active compression is at
    most (11055 + 3*d) / |K|. The 2*d + 28 challenges are the gate weight,
    d selector coordinates, d call rounds, 14 gate rounds, 4 memory
    coordinates, one batching scalar and 8 word rounds. -/
theorem interactive (two : (1 : K) + 1 = 0) (a : Fin (2^d) → Bits) (n : ℕ) (cap : n ≤ 2^d)
    (bad : ∃ i, i.val < n ∧ ¬ valid (block (a i)) (carryTape (a i)) (output (a i)))
    (gen : K) (p : Strategy K d) :
    count a n gen p * Fintype.card K ≤ (11055 + 3*d) * Fintype.card K ^ (2*d+28) := by
  have h := Binding.combine (fun z : K × (Fin d → K) => 0 = Binding.actual (table a n) z.1 z.2)
    (Fintype.card K) (Fintype.card K ^ d * (Fintype.card K ^ 14 * suffix K))
    (11007+d) (2*d+48) (fun z => pointPaths a n z.1 gen z.2 (p z.1 z.2))
    (prefix_bound two _ (Binding.bad_table two a n bad))
    (fun z => (point_bound two a n cap z.1 gen z.2 (p z.1 z.2)).all)
    (fun z => (point_bound two a n cap z.1 gen z.2 (p z.1 z.2)).sound)
  apply h.trans_eq
  rw [show 11007+d+(2*d+48) = 11055+3*d by omega,
    show 2*d+28 = 1+d+(d+(14+(4+(1+8)))) by omega]
  simp only [suffix, Fintype.card_prod, Fintype.card_fun, Fintype.card_fin, pow_add, pow_one]

theorem full_size (two : (1 : K) + 1 = 0) (card : Fintype.card K = 2^192)
    (a : Fin (2^d) → Bits) (n : ℕ) (cap : n ≤ 2^d) (bound : d ≤ 20)
    (bad : ∃ i, i.val < n ∧ ¬ valid (block (a i)) (carryTape (a i)) (output (a i)))
    (gen : K) (p : Strategy K d) :
    count a n gen p * 2^192 ≤ 11115 * Fintype.card K ^ (2*d+28) := by
  rw [← card]
  exact (interactive two a n cap bad gen p).trans (Nat.mul_le_mul_right _ (by omega))

end FatPointer.HashRounds.Soundness
