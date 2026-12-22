module

public import SignatureSpec
public import SignatureEncoding

/-!
The deterministic signing-side domains and WOTS-MT chain equations of
SLINCS-128[BLAKE3], [revision 2026-12-10-r2](https://github.com/ShieldedLabs/blincs-paper/blob/9823330ce6b0c512a507ab623e3b73f7960134cb/BLINCS_SPEC.tex#L327-L346).
This is a mathematical model for functional correctness. Inputs include
the entire 64-byte keypair seed. There is no key store or randomness API.
-/

@[expose] public section
namespace SignatureSpec.Signing

abbrev Seed := Bytes 64
def secretPart (seed : Seed) : Bytes 32 := field seed 0 32 (by decide)
def publicPart (seed : Seed) : Bytes 32 := field seed 32 32 (by decide)

theorem seed_parts (secret p : Bytes 32) :
    secretPart (join secret p) = secret ∧ publicPart (join secret p) = p :=
  ⟨field_left .., field_right ..⟩

/-- The four structured domains needed in addition to the eight domains
    already present in the verification model. -/
inductive SignAddress where
  | saltKey
  | forestPair (j : Slot) (i : Fin 16) (pair : Fin 1024)
  | chainPair (l : Layer) (tree : Fin (2 ^ 22)) (leaf : Fin (2 ^ 14)) (pair : Fin 32)
  | subkey

namespace SignAddress
def tag : SignAddress → Nat
  | .saltKey => 3
  | .forestPair .. => 4
  | .chainPair .. => 8
  | .subkey => 12

def payload : SignAddress → Nat
  | .saltKey | .subkey => 0
  | .forestPair j i r => j.val * 2^14 + i.val * 2^10 + r.val
  | .chainPair l t g r => l.val * 2^41 + t.val * 2^19 + g.val * 2^5 + r.val

def counter (a : SignAddress) : Nat := a.tag * 2 ^ 54 + a.payload

theorem counter_bounds (a : SignAddress) :
    2 ^ 54 ≤ a.counter ∧ a.counter < 2 ^ 58 ∧ 64 * a.counter + 32 < 2 ^ 64 := by
  cases a <;> simp only [counter, tag, payload] <;> omega

theorem counter_tag (a : SignAddress) : a.counter / 2 ^ 54 = a.tag := by
  cases a <;> simp only [counter, tag, payload] <;> omega

theorem counter_injective : Function.Injective counter := by
  intro a b h
  have ht : a.tag = b.tag := by rw [← counter_tag a, h, counter_tag]
  cases a <;> cases b <;> simp [tag] at ht
  all_goals simp only [counter, tag, payload] at h
  all_goals simp [Fin.ext_iff]
  all_goals omega

theorem disjoint (a : SignAddress) (b : Address) : a.counter ≠ b.counter := by
  intro h
  have ht : a.tag = b.tag := by rw [← a.counter_tag, h, b.counter_tag]
  cases a <;> cases b <;> simp [tag, Address.tag] at ht

end SignAddress

def prf {n : Nat} (key : Bytes 32) (a : SignAddress) (input : Bytes n) (_ : n ≤ 64) :
    Bytes 32 :=
  ⟨ApplicationHash.xof key.val input.val a.counter, ApplicationHash.xof_length ..⟩

/-- One XOF call on the empty block determines two successive 16-byte
    values. Even positions use the first half and odd positions the second. -/
def paired (seed : Seed) (a : SignAddress) (index : Nat) : Node :=
  let both := prf (secretPart seed) a (⟨[], rfl⟩ : Bytes 0) (by decide)
  field both (16 * (index % 2)) 16 (by omega)

def forestSecret (seed : Seed) (j : Slot) (i : Fin 16) (g : Fin 2048) : Node :=
  paired seed (.forestPair j i ⟨g.val / 2, by omega⟩) g.val

def chainSecret (seed : Seed) (l : Layer) (tree : Fin (2 ^ 22)) (leaf : Fin (2 ^ 14))
    (c : Fin 64) : Node :=
  paired seed (.chainPair l tree leaf ⟨c.val / 2, by omega⟩) c.val

def advance (p : Bytes 32) (l : Layer) (tree : Fin (2 ^ 22)) (leaf : Fin (2 ^ 14))
    (c : Fin 64) (x : Node) (s : Fin 4) : Node :=
  nodeHash p (.chain l tree leaf c s) x (by decide)

/-- The signing prefix ends exactly where the verifier's suffix starts. -/
theorem chain_partition : ∀ count : Fin 5,
    (List.finRange 4).take (4 - count.val) ++ steps count = List.finRange 4 := by
  decide

def chainElement (seed : Seed) (l : Layer) (tree : Fin (2 ^ 22)) (leaf : Fin (2 ^ 14))
    (c : Fin 64) (count : Fin 5) : Node :=
  ((List.finRange 4).take (4 - count.val)).foldl (advance (publicPart seed) l tree leaf c)
    (chainSecret seed l tree leaf c)

def endpoint (seed : Seed) (l : Layer) (tree : Fin (2 ^ 22)) (leaf : Fin (2 ^ 14))
    (c : Fin 64) : Node :=
  (List.finRange 4).foldl (advance (publicPart seed) l tree leaf c) (chainSecret seed l tree leaf c)

theorem chain_correct (seed : Seed) (l : Layer) (tree : Fin (2 ^ 22)) (leaf : Fin (2 ^ 14))
    (c : Fin 64) (count : Fin 5) :
    (steps count).foldl (advance (publicPart seed) l tree leaf c)
        (chainElement seed l tree leaf c count) = endpoint seed l tree leaf c := by
  unfold chainElement
  rw [← List.foldl_append, chain_partition]
  rfl

/-- Fold the 64 endpoints along the specified 64 → 16 → 4 → 1 tree. -/
def foldChains (p : Bytes 32) (l : Layer) (tree : Fin (2 ^ 22)) (leaf : Fin (2 ^ 14))
    (ends : Fin 64 → Node) : Node :=
  let first := quad p 16 (fun q => .wotsQuad l tree leaf 0 q) ends
  let second := quad p 4 (fun q => .wotsQuad l tree leaf 1 (q.castLE (by decide))) first
  quad p 1 (fun _ => .wotsQuad l tree leaf 2 0) second 0

def wotsPublicKey (seed : Seed) (l : Layer) (tree : Fin (2 ^ 22)) (leaf : Fin (2 ^ 14)) : Node :=
  foldChains (publicPart seed) l tree leaf (endpoint seed l tree leaf)

def wotsElements (seed : Seed) (j : Slot) (l : Layer) (d : Node) : Fin 64 → Node :=
  let counts := stepCounts d
  fun c => chainElement seed l (treeAt j l) (leafField j l) c (counts.get c)

/-- For every input digest, the existing byte-level WOTS verifier recovers
    the same leaf as key generation from the 64 honest signature elements. -/
theorem wots_correct (seed : Seed) (sig : Signature) (j : Slot) (l : Layer) (d : Node)
    (read : ∀ c : Fin 64, Piece.read sig (.ht l ⟨c.val, by omega⟩) = wotsElements seed j l d c) :
    wotsKey (publicPart seed) sig j l d = wotsPublicKey seed l (treeAt j l) (leafField j l) := by
  let verify := fun c : Fin 64 =>
    (steps ((stepCounts d).get c)).foldl (advance (publicPart seed) l (treeAt j l) (leafField j l) c)
      (Piece.read sig (.ht l ⟨c.val, by omega⟩))
  have all : verify = endpoint seed l (treeAt j l) (leafField j l) := by
    funext c
    unfold verify
    rw [read c]
    exact chain_correct seed l (treeAt j l) (leafField j l) c ((stepCounts d).get c)
  exact congrArg (foldChains (publicPart seed) l (treeAt j l) (leafField j l)) all

end SignatureSpec.Signing
