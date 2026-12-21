module

public import Compression
public import Encoding
public import Folds

@[expose] public section

/-!
The v3 parent checks the public WHIR walk and proves Merkle authentication
and the row equations in a single packed compression circuit. These are
deterministic identities for the split. They assume the compression gates,
equalities and field equations hold. They do not assume hash injectivity.
-/
namespace FatPointer.MergeAuth

open Blake3

abbrev Message := Vector Word 16

/-- One full block of a keyed single-chunk BLAKE3 digest. -/
def block (cv : Digest) (first last : Bool) (msg : Message) : Block :=
  ⟨cv, msg, #v[0, 0, 64, (if first then 17 else 16) + (if last then 10 else 0)]⟩

def chain : Digest → Bool → List Message → Digest
  | cv, _, [] => cv
  | cv, first, m :: ms =>
    chain (compress (block cv first ms.isEmpty m)) false ms

/-- A call's eight output words are the next call's input chaining value. -/
def Linked : Digest → Bool → List Message → Digest → Prop
  | cv, _, [], out => cv = out
  | cv, first, m :: ms, out =>
    ∃ tape mid, valid (block cv first ms.isEmpty m) tape mid ∧ Linked mid false ms out

theorem linked_iff (cv : Digest) (first : Bool) (ms : List Message) (out : Digest) :
    Linked cv first ms out ↔ chain cv first ms = out := by
  induction ms generalizing cv first with
  | nil => simp [Linked, chain]
  | cons m ms ih =>
    simp only [Linked, valid_iff, ih, chain]
    constructor
    · rintro ⟨_, _, ⟨_, rfl⟩, h⟩
      exact h
    · intro h
      exact ⟨_, _, ⟨rfl, rfl⟩, h⟩

/-- Prefix elision uses nonterminal flags. At least one block remains. -/
def prefixCV : Digest → Bool → List Message → Digest
  | cv, _, [] => cv
  | cv, first, m :: ms => prefixCV (compress (block cv first false m)) false ms

theorem skip_prefix (cv : Digest) (ps : List Message) (m : Message) (ms : List Message) :
    chain cv true (ps ++ m :: ms) = chain (prefixCV cv true ps) ps.isEmpty (m :: ms) := by
  have go (start : Bool) :
      chain cv start (ps ++ m :: ms) =
        chain (prefixCV cv start ps) (start && ps.isEmpty) (m :: ms) := by
    induction ps generalizing cv start with
    | nil => simp [prefixCV]
    | cons p ps ih =>
      rw [List.cons_append, chain, prefixCV]
      have nonempty : (ps ++ m :: ms).isEmpty = false := by cases ps <;> rfl
      rw [nonempty, List.isEmpty_cons]
      simpa using ih (compress (block cv start false p)) false
  simpa using go true

def parent (key left right : Digest) : Digest := chain key true [left ++ right]

def climb (key : Digest) : ℕ → Digest → List Digest → Digest
  | _, leaf, [] => leaf
  | i, leaf, s :: ss =>
    let pair := if i % 2 = 0 then parent key leaf s else parent key s leaf
    climb key (i / 2) pair ss

/-- For a sampled path the sibling may itself be a constrained digest. -/
def Path (key : Digest) : ℕ → Digest → List Digest → Digest → Prop
  | _, leaf, [], root => leaf = root
  | i, leaf, s :: ss, root =>
    ∃ mid, Linked key true [if i % 2 = 0 then leaf ++ s else s ++ leaf] mid ∧
      Path key (i / 2) mid ss root

theorem path_iff (key : Digest) (i : ℕ) (leaf : Digest) (ss : List Digest) (root : Digest) :
    Path key i leaf ss root ↔ climb key i leaf ss = root := by
  induction ss generalizing i leaf with
  | nil => rfl
  | cons s ss ih =>
    by_cases h : i % 2 = 0 <;> simp [Path, climb, linked_iff, ih, h, parent]

/-- The public projections are unambiguously encoded in 24-byte slots. -/
def batchBytes (values : List Encoding.Word) := Encoding.bytes (values.flatMap Encoding.word)

theorem batch_size (values : List Encoding.Word) :
    (batchBytes values).length = values.length * 24 := by
  rw [batchBytes, Encoding.bytes_length,
    Encoding.uniform_length (f := Encoding.word) (k := 3) (by intro; rfl), Nat.mul_assoc]

theorem batch_unique : Function.Injective batchBytes := by
  apply Encoding.bytes_inj.comp
  apply Encoding.uniform_inj (k := 3) (by decide) (by intro; rfl)
  rintro ⟨a,b,c⟩ ⟨x,y,z⟩ h
  simpa [Encoding.word] using h

section Rows
variable {K : Type} [Field K]

def dot : List K → List K → K
  | w :: ws, x :: xs => w * x + dot ws xs
  | _, _ => 0

def pairs (a : K) : List K → List K
  | x :: y :: xs => (x + a * (x + y)) :: pairs a xs
  | [x] => [x + a * x]
  | [] => []

def split (a : K) : List K → List K
  | w :: ws => (w + a * w) :: (a * w) :: split a ws
  | [] => []

theorem split_dot (a : K) (ws xs : List K) :
    dot (split a ws) xs = dot ws (pairs a xs) := by
  induction ws generalizing xs with
  | nil => simp [split, dot]
  | cons w ws ih =>
    match xs with
    | [] => simp [dot, pairs]
    | [x] => simp [split, dot, pairs]; ring
    | x :: y :: xs =>
      rw [split, dot, dot, pairs, dot, ih]
      ring

def weights : List K → List K
  | [] => [1]
  | a :: rest => split a (weights rest)

def foldRow : List K → List K → K
  | [], xs => xs.headD 0
  | a :: rest, xs => foldRow rest (pairs a xs)

theorem linear_fold (alphas xs : List K) :
    dot (weights alphas) xs = foldRow alphas xs := by
  induction alphas generalizing xs with
  | nil => cases xs <;> simp [weights, foldRow, dot]
  | cons a rest ih => rw [weights, foldRow, split_dot, ih]

/-- Move the level-zero reversal onto the public coefficients. -/
theorem reverse_dot (ws xs : List K) (h : ws.length = xs.length) :
    dot ws.reverse xs = dot ws xs.reverse := by
  have snoc (as bs : List K) (a b : K) (e : as.length = bs.length) :
      dot (as ++ [a]) (bs ++ [b]) = dot as bs + a * b := by
    induction as generalizing bs with
    | nil => cases bs <;> simp_all [dot]
    | cons x as ih =>
      cases bs with
      | nil => simp at e
      | cons y bs =>
        simp only [List.length_cons, Nat.succ.injEq] at e
        simp only [List.cons_append, dot, ih bs e, add_assoc]
  have both (as bs : List K) (e : as.length = bs.length) :
      dot as.reverse bs.reverse = dot as bs := by
    induction as generalizing bs with
    | nil => cases bs <;> simp_all [dot]
    | cons x as ih =>
      cases bs with
      | nil => simp at e
      | cons y bs =>
        simp only [List.length_cons, Nat.succ.injEq] at e
        rw [List.reverse_cons, List.reverse_cons, snoc _ _ _ _ (by simpa using e),
          ih bs e, dot, add_comm]
  simpa using both ws xs.reverse (by simpa using h)

theorem initial_projection (alphas xs : List K) (h : (weights alphas).length = xs.length) :
    dot (weights alphas).reverse xs = foldRow alphas xs.reverse := by
  rw [reverse_dot _ _ h, linear_fold]

/-- Extension rows are triples of base words embedded in K. -/
def unpack (u v : K) (x : K × K × K) := x.1 + u*x.2.1 + v*x.2.2
def expand (u v : K) (w : K) := [w, u*w, v*w]
def limbs (x : K × K × K) := [x.1, x.2.1, x.2.2]

theorem extension_dot (u v : K) (ws : List K) (xs : List (K × K × K)) :
    dot (ws.flatMap (expand u v)) (xs.flatMap limbs) = dot ws (xs.map (unpack u v)) := by
  induction ws generalizing xs with
  | nil => simp [dot]
  | cons w ws ih =>
    cases xs with
    | nil => simp [dot]
    | cons x xs =>
      simp only [List.flatMap_cons, expand, limbs, List.cons_append, List.nil_append,
        List.map_cons, dot, unpack, ih]
      ring

theorem extension_projection (u v : K) (alphas : List K) (xs : List (K × K × K)) :
    dot ((weights alphas).flatMap (expand u v)) (xs.flatMap limbs) =
      foldRow alphas (xs.map (unpack u v)) := by
  rw [extension_dot, linear_fold]

/-- Deduplicate the Merkle leaves while retaining every sample's coefficient. -/
theorem shared_leaf {n q : ℕ} (pos : Fin q → Fin n) (w : Fin q → K) (x : Fin n → K) :
    (∑ j, (∑ i, if pos i = j then w i else 0) * x j) = ∑ i, w i * x (pos i) := by
  simp only [Finset.sum_mul]
  rw [Finset.sum_comm]
  simp

/-- The parent can replace a nonfinal batch in the public continuation
    with one scalar, provided it also enforces the projection. The final
    level retains a separate constraint for every query, including repeats. -/
theorem split_checks {n q m r : ℕ} (pos : Fin q → Fin n) (w : Fin q → K)
    (rows : Fin n → List K) (alphas : List K)
    (last : Fin r → Fin m) (tail : Fin m → List K) (betas : List K)
    (expected : Fin r → K) (continueWith : K → Prop) :
    (∃ value,
      (∑ j, (∑ i, if pos i = j then w i else 0) * dot (weights alphas) (rows j)) = value ∧
      (∀ i, dot (weights betas) (tail (last i)) = expected i) ∧ continueWith value) ↔
    (∀ i, foldRow betas (tail (last i)) = expected i) ∧
      continueWith (∑ i, w i * foldRow alphas (rows (pos i))) := by
  simp only [linear_fold]
  rw [shared_leaf pos w (fun j => foldRow alphas (rows j))]
  simp

end Rows
end FatPointer.MergeAuth
