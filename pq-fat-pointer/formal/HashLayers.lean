module

public import HashSelector

@[expose] public section

/-! The two BLAKE3 reductions in engine/src/gkr.rs. A block has one lane
    for the carry gates and 64 lanes for the linear wiring. Adjacent
    blocks are paired, without mixing the lanes inside each block. -/
namespace FatPointer.HashRounds.Layer

variable {K : Type} [Field K] {n d : ℕ}

abbrev Grid (K : Type) (n d : ℕ) := Fin (2^d) → Fin n → Triple K

def term (u : Triple K) := u.x * u.y + u.z

def cross (u v : Triple K) := (u.x + v.x) * (u.y + v.y)

def mix (u v : Triple K) (r : K) : Triple K :=
  ⟨u.x + r * (u.x + v.x), u.y + r * (u.y + v.y), u.z + r * (u.z + v.z)⟩

theorem mix_term (two : (1 : K) + 1 = 0) (u v : Triple K) (r : K) :
    term (mix u v r) = LinkSumcheck.step (term u + term v) (term u, cross u v) r := by
  simp only [term, mix, cross]
  rw [← LinkSumcheck.fold_product two]
  simp only [LinkSumcheck.step]
  ring

def sum (a : Grid K n d) := ∑ i, ∑ j, term (a i j)

def coeff (a : Grid K n (d+1)) : K × K :=
  (∑ i, ∑ j, term (pair a 0 i j), ∑ i, ∑ j, cross (pair a 0 i j) (pair a 1 i j))

def fold (a : Grid K n (d+1)) (x : K) : Grid K n d :=
  fun i j => mix (pair a 0 i j) (pair a 1 i j) x

theorem sum_pairs (a : Grid K n (d+1)) :
    sum a = ∑ i, ∑ j, (term (pair a 0 i j) + term (pair a 1 i j)) := by
  refine (Equiv.sum_comp (finProdFinEquiv (m := 2^d) (n := 2))
    (fun i => ∑ j, term (a i j))).symm.trans ?_
  rw [Fintype.sum_prod_type]
  apply Finset.sum_congr rfl
  intro i _
  rw [Fin.sum_univ_two, Finset.sum_add_distrib]
  rfl

theorem round (two : (1 : K) + 1 = 0) (a : Grid K n (d+1)) (t : K) :
    LinkSumcheck.step (sum a) (coeff a) t = sum (fold a t) := by
  rw [sum_pairs]
  simp only [coeff, sum, fold, mix_term two, LinkSumcheck.step, mul_add, Finset.mul_sum,
    Finset.sum_add_distrib]

/-- The verifier gets just the constant and quadratic coefficient
    of each message. It derives the linear coefficient from the claim. -/
def read : {k : ℕ} → Grid K n k → (Fin k → K) → K → K
  | 0, _, _, c => c
  | _+1, a, t, c =>
    read (fold a (t 0)) (Fin.tail t) (LinkSumcheck.step c (coeff a) (t 0))

def last : {k : ℕ} → Grid K n k → (Fin k → K) → Fin n → Triple K
  | 0, a, _ => a 0
  | _+1, a, t => last (fold a (t 0)) (Fin.tail t)

theorem read_last (two : (1 : K) + 1 = 0) (a : Grid K n d) (t : Fin d → K) :
    read a t (sum a) = ∑ j, term (last a t j) := by
  induction d with
  | zero => simp [read, sum, last]
  | succ d ih => rw [read, round two, ih, last]

theorem last_component (a : Grid K n d) (t : Fin d → K) (j : Fin n)
    (f : Triple K → K)
    (lin : ∀ (u v : Triple K) (x : K), f (mix u v x) = (1 + x) * f u + x * f v) :
    f (last a t j) = mass (List.ofFn t) (d := d) (fun i => f (a i j)) := by
  induction d with
  | zero => simp [last, mass, Wiring.eqWeight]
  | succ d ih =>
    rw [last, ih, List.ofFn_succ, mass_pairs]
    unfold mass
    apply Finset.sum_congr rfl
    intro i _
    exact congrArg (_ * ·) (lin (pair a 0 i j) (pair a 1 i j) (t 0))

/-- Padding a sequence of triples with zero triples adds nothing to
    a weighted sum when the scalar function sends the zero triple to 0. -/
theorem pad_sum {a b : ℕ} (μ : ℕ → K) (v : Fin a → Triple K) (f : Triple K → K)
    (zero : f ⟨0, 0, 0⟩ = 0) :
    (∑ i : Fin (a+b), μ i.val * f (Fin.append v (fun _ : Fin b => ⟨0, 0, 0⟩) i)) =
      ∑ i : Fin a, μ i.val * f (v i) := by
  simp [Fin.sum_univ_add, zero]

def scale (w : K) (v : Triple K) : Triple K := ⟨v.x * w, v.y, v.z * w⟩

/-- One group per wire word, one slot per bit, then 5,376 zero triples. -/
def gates (w : Gate → K) (v : Row K) : Grid K 1 14 := fun i _ =>
  Fin.append (fun j : Fin (344*32) =>
    let g := finProdFinEquiv.symm j
    scale (w g) (v g)) (fun _ : Fin 5376 => ⟨0, 0, 0⟩) i

theorem gate_sum (w : Gate → K) (v : Row K) (μ : ℕ → K) (f : Triple K → K)
    (zero : f ⟨0, 0, 0⟩ = 0) :
    (∑ i, μ i.val * f (gates w v i 0)) =
      ∑ g, μ (finProdFinEquiv g).val * f (scale (w g) (v g)) := by
  refine (pad_sum (a := 344*32) (b := 5376) μ
    (fun j => scale (w (finProdFinEquiv.symm j)) (v (finProdFinEquiv.symm j))) f zero).trans ?_
  rw [← Equiv.sum_comp (finProdFinEquiv (m := 344) (n := 32))]
  simp only [Equiv.symm_apply_apply]

theorem sum_gates (w : Gate → K) (v : Row K) :
    sum (gates w v) = residual w v := by
  have h := gate_sum w v (fun _ => 1) term (by simp [term])
  simp only [one_mul] at h
  simp only [sum, Fin.sum_univ_one, h, residual]
  apply Finset.sum_congr rfl
  intro i _
  simp only [term, scale]
  ring

theorem read_gates (two : (1 : K) + 1 = 0) (w : Gate → K) (v : Row K) (t : Fin 14 → K) :
    read (gates w v) t (residual w v) = term (last (gates w v) t 0) := by
  rw [← sum_gates, read_last two, Fin.sum_univ_one]

def weight (t : Fin 14 → K) (g : Gate) := Wiring.eqWeight (List.ofFn t) (finProdFinEquiv g).val

theorem gate_component (w : Gate → K) (v : Row K) (t : Fin 14 → K)
    (f : Triple K → K) (zero : f ⟨0, 0, 0⟩ = 0)
    (lin : ∀ (u v : Triple K) (x : K), f (mix u v x) = (1 + x) * f u + x * f v) :
    f (last (gates w v) t 0) = ∑ g, weight t g * f (scale (w g) (v g)) := by
  rw [last_component _ _ _ _ lin]
  exact gate_sum w v _ _ zero

/-- The second layer pads 186 words to 256, keeping all 64 bit
    positions of each word as separate lanes. -/
def padded (q : BitIndex → K) (i : Fin (2^8)) (j : Fin 64) :=
  Fin.append q (fun _ : Fin 4480 => (0 : K)) (finProdFinEquiv (i, j))

def words (c q : BitIndex → K) : Grid K 64 8 :=
  fun i j => ⟨padded c i j, padded q i j, 0⟩

def dot (c q : BitIndex → K) := ∑ j, c j * q j

theorem pad_dot {a b : ℕ} {I : Type} [Fintype I] (e : I ≃ Fin (a+b)) (c q : Fin a → K) :
    (∑ i, Fin.append c (fun _ : Fin b => (0 : K)) (e i) *
      Fin.append q (fun _ : Fin b => (0 : K)) (e i)) = ∑ i, c i * q i := by
  refine (Equiv.sum_comp e (fun i => Fin.append c (fun _ : Fin b => (0 : K)) i *
      Fin.append q (fun _ : Fin b => (0 : K)) i)).trans ?_
  simp [Fin.sum_univ_add]

theorem sum_words (c q : BitIndex → K) : sum (words c q) = dot c q := by
  simp only [sum, term, words, add_zero]
  rw [← Fintype.sum_prod_type']
  unfold dot padded
  have eq := pad_dot (a := 11904) (b := 4480) (finProdFinEquiv (m := 2^8) (n := 64)) c q
  exact eq

def slices (q : BitIndex → K) (r : Fin 8 → K) : Fin 64 → K :=
  fun j => mass (List.ofFn r) (d := 8) (fun i => padded q i j)

/-- Verifier's final dot product, using the 64 supplied slices. -/
def checkSlices (c : BitIndex → K) (r : Fin 8 → K) (s : Fin 64 → K) :=
  ∑ i : Fin (2^8), Wiring.eqWeight (List.ofFn r) i.val * ∑ j, padded c i j * s j

theorem read_words (two : (1 : K) + 1 = 0) (c q : BitIndex → K) (r : Fin 8 → K) :
    read (words c q) r (dot c q) = checkSlices c r (slices q r) := by
  rw [← sum_words, read_last two]
  simp only [checkSlices, Finset.mul_sum]
  rw [Finset.sum_comm (s := Finset.univ) (t := Finset.univ)]
  apply Finset.sum_congr rfl
  intro j _
  have hx := last_component (words c q) r j Triple.x (by intros; simp [mix]; ring)
  have hy := last_component (words c q) r j Triple.y (by intros; simp [mix]; ring)
  have hz := last_component (words c q) r j Triple.z (by intros; simp [mix]; ring)
  rw [term, hx, hy, hz]
  simp only [slices, mass, words, mul_zero, Finset.sum_const_zero, add_zero, Finset.sum_mul,
    mul_assoc]

/-- Combine the three linear forms for one gate with the same weights
    that are passed to the reverse circuit in `gkr::wiring`. -/
def combine (a b c : K) (m : Triple (Form K)) : Form K :=
  ⟨fun j => a * m.x.coeff j + b * m.y.coeff j + c * m.z.coeff j,
    a * m.x.iv + b * m.y.iv + c * m.z.iv⟩

theorem combine_value (a b c : K) (m : Triple (Form K)) (q : BitIndex → K) (v : K) :
    (combine a b c m).value q v =
      a * m.x.value q v + b * m.y.value q v + c * m.z.value q v := by
  simp only [Form.value, combine, mul_add, add_mul, Finset.sum_add_distrib, Finset.mul_sum,
    mul_assoc]
  ring

def gather (f : Gate → Form K) : Form K :=
  ⟨fun j => ∑ g, (f g).coeff j, ∑ g, (f g).iv⟩

theorem gather_value (f : Gate → Form K) (q : BitIndex → K) (v : K) :
    (gather f).value q v = ∑ g, (f g).value q v := by
  simp only [Form.value, gather, Finset.sum_mul, Finset.sum_add_distrib]
  rw [Finset.sum_comm]

def gateForm (m : Gate → Triple (Form K)) (w : Gate → K) (t : Fin 14 → K) (b : K) :=
  gather fun g => combine (weight t g * w g) (weight t g * b)
    (weight t g * w g * (b*b)) (m g)

theorem gate_value (m : Gate → Triple (Form K)) (w : Gate → K)
    (t : Fin 14 → K) (b : K) (q : BitIndex → K) (v : K) :
    let u := last (gates w (evaluate m q v)) t 0
    u.x + b * (u.y + b * u.z) = (gateForm m w t b).value q v := by
  dsimp only
  rw [gate_component _ _ _ Triple.x rfl (by intros; simp [mix]; ring),
      gate_component _ _ _ Triple.y rfl (by intros; simp [mix]; ring),
      gate_component _ _ _ Triple.z rfl (by intros; simp [mix]; ring)]
  simp only [gateForm, gather_value, combine_value, scale, evaluate,
    Finset.mul_sum, ← Finset.sum_add_distrib]
  apply Finset.sum_congr rfl
  intro g _
  ring

/-- Coefficients for the two low memory limbs are supplied independently.
    The third limb of each cell is zero. -/
def wiring (p : Form K) (b : K) (lo hi : BitIndex → K) (j : BitIndex) :=
  p.coeff j + b^3 * lo j + b^4 * hi j

theorem wiring_dot (p : Form K) (b : K) (lo hi q : BitIndex → K) :
    dot (wiring p b lo hi) q =
      dot p.coeff q + b^3 * dot lo q + b^4 * dot hi q := by
  simp only [wiring, dot, add_mul, mul_assoc, Finset.sum_add_distrib, Finset.mul_sum]

def claim (v c b : K) (u : Triple K) (l h : K) : K :=
  v * c + u.x + b * (u.y + b * (u.z + b * (l + b * h)))

theorem wiring_claim (two : (1 : K) + 1 = 0) (m : Gate → Triple (Form K)) (w : Gate → K)
    (t : Fin 14 → K) (b : K) (q lo hi : BitIndex → K) (v : K) :
    let p := gateForm m w t b
    let u := last (gates w (evaluate m q v)) t 0
    claim v p.iv b u (dot lo q) (dot hi q) = dot (wiring p b lo hi) q := by
  intro p u
  have base : u.x + b * (u.y + b * u.z) = p.value q v := gate_value m w t b q v
  rw [wiring_dot]
  calc
    _ = (u.x + b * (u.y + b * u.z)) + v * p.iv + b^3 * dot lo q + b^4 * dot hi q := by
      unfold claim
      ring
    _ = _ := by
      rw [base, Form.value, mul_comm v p.iv, add_assoc _ (p.iv * v) (p.iv * v),
        LinkSumcheck.cancel two, add_zero]
      rfl

/-- Each of the first nine VM cells holds two 64-bit limbs. The weights
    use powers of the binary basis generator, starting at the low bit. -/
def limb (memory : Fin 4 → K) (gen : K) (k : Fin 2) (j : BitIndex) : K :=
  if j.val < 1152 ∧ j.val / 64 % 2 = k.val then
    Wiring.eqWeight (List.ofFn memory) (j.val / 128) * gen^(j.val % 64)
  else 0

/-- The call reduction, both GKR layers and the final 64-slice check
    agree for every honest table represented by the given wire forms.
    This statement leaves the bit commitments and wire extraction outside
    the model. The verifier challenges are arbitrary field values. -/
theorem complete (two : (1 : K) + 1 = 0) (calls : ℕ) (cap : calls ≤ 2^d)
    (a : Table K d) (q : Fin (2^d) → BitIndex → K)
    (m : Gate → Triple (Form K)) (w : Gate → K)
    (ok : ∀ i, initial (a i))
    (rows : ∀ i, a i = evaluate m (q i) (if i.val < calls then 1 else 0))
    (s t : Fin d → K) (g : Fin 14 → K) (mem : Fin 4 → K) (gen b : K) (r : Fin 8 → K) :
    let x := foldBits q t
    let v := activeWeight (List.ofFn t) calls
    let u := last (gates w (evaluate m x v)) g 0
    let p := gateForm m w g b
    let lo := limb mem gen 0
    let hi := limb mem gen 1
    let coeffs := wiring p b lo hi
    ∃ c, reaches w a 0 s t 0 c ∧
      read (gates w (evaluate m x v)) g c = term u ∧
      read (words coeffs x) r (claim v p.iv b u (dot lo x) (dot hi x)) =
        checkSlices coeffs r (slices x r) := by
  intro x v u p lo hi coeffs
  refine ⟨residual w (folded a t), HashRounds.complete two w a s t ok, ?_, ?_⟩
  · rw [projection two calls cap a q t m rows]
    exact read_gates two w (evaluate m x v) g
  · have eq : claim v p.iv b u (dot lo x) (dot hi x) = dot coeffs x :=
      wiring_claim two m w g b x lo hi v
    rw [eq]
    exact read_words two coeffs x r

end FatPointer.HashRounds.Layer
