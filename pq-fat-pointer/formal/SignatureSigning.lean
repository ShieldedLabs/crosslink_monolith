module

public import SignatureChains
public import SignatureTree

/-!
Deterministic equations of the uncached
[KeyGen_internal and Sign_internal algorithms](https://github.com/ShieldedLabs/blincs-paper/blob/9823330ce6b0c512a507ab623e3b73f7960134cb/BLINCS_SPEC.tex#L435-L469)
for one 32-byte application message. This model takes fixed-width key and
randomness material as inputs. It specifies mathematical outputs, independently
of evaluation order or the sharing of intermediate tree nodes. It does not
model a production signer, entropy source, side channels or persistent caches.
-/

@[expose] public section
namespace SignatureSpec.Signing

/-- Compute the salt from the keypair seed, signing randomness and message. -/
def deriveSalt (seed : Seed) (message random : Bytes 32) : Bytes 32 :=
  let subkey := prf (secretPart seed) .subkey (publicPart seed) (by decide)
  let key := prf subkey .saltKey random (by decide)
  ⟨ApplicationHash.keyed key.val message.val, ApplicationHash.keyed_length ..⟩

/-- A whole FORS tree. Its definition is independent of the selected leaf. -/
def forestTree (seed : Seed) (j : Slot) (i : Fin 16) : Tree 11 where
  p := publicPart seed
  leaf := fun g =>
    nodeHash (publicPart seed) (.forsLeaf j i g) (forestSecret seed j i g) (by decide)
  address := fun k u =>
    .forsNode j i ⟨k.val + 1, by omega⟩
      (u.castLE (Nat.pow_le_pow_right (by decide : 0 < 2) (Nat.sub_le 11 _)))

/-- Fold all 16 tree roots to produce the input to layer zero. -/
def forestValue (seed : Seed) (j : Slot) : Node :=
  let roots := fun i => (forestTree seed j i).root
  let first := quad (publicPart seed) 4 (fun q => .forsQuad j 0 q) roots
  quad (publicPart seed) 1 (fun _ => .forsQuad j 1 0) first 0

/-- A hypertree subtree whose leaves are the full WOTS-MT public keys. -/
def layerTree (seed : Seed) (l : Layer) (tree : Fin (2 ^ 22)) : Tree (height l) where
  p := publicPart seed
  leaf := fun g => wotsPublicKey seed l tree
    (g.castLE (Nat.pow_le_pow_right (by decide) (height_bounds l).2))
  address := fun k u =>
    have bound := (height_bounds l).2
    .htNode l tree ⟨k.val + 1, by omega⟩
      (u.castLE (Nat.pow_le_pow_right (by decide) (by omega)))

/-- The only tree in layer two determines the public root for all messages. -/
def keyGen (seed : Seed) : Bytes 48 :=
  join (publicPart seed) (layerTree seed 2 0).root

theorem key_parts (seed : Seed) :
    publicSeed (keyGen seed) = publicPart seed ∧
    publicRoot (keyGen seed) = (layerTree seed 2 0).root :=
  ⟨field_left .., field_right ..⟩

def subtreeRoot (seed : Seed) (j : Slot) (l : Layer) : Node :=
  (layerTree seed l (treeAt j l)).root

theorem top_root (seed : Seed) (j : Slot) :
    subtreeRoot seed j 2 = publicRoot (keyGen seed) := by
  rw [subtreeRoot, show treeAt j 2 = 0 from Fin.ext (tree_limits j).2.2, (key_parts seed).2]

/-- At each layer the selected WOTS-MT key signs the previous root. -/
def inputs (seed : Seed) (j : Slot) : Vector Node 3 :=
  #v[forestValue seed j, subtreeRoot seed j 0, subtreeRoot seed j 1]

/-- The signer discloses the selected FORS values, the WOTS-MT signing
    prefixes and the actual siblings from each of the three subtrees. -/
def components (seed : Seed) (r : Bytes 32) (selected : Selection) : Components :=
  let j := selected.slot
  let ds := inputs seed j
  { randomizer := r
    disclosed := fun i => forestSecret seed j i (selected.leaf i)
    forestPath := fun i => (forestTree seed j i).sibling (selected.leaf i)
    chain := fun l => wotsElements seed j l (ds.get l)
    layerPath := fun l => (layerTree seed l (treeAt j l)).sibling (leafAt j l) }

/-- Candidate signature at the internal test-vector interface. -/
def signature (seed : Seed) (message random : Bytes 32) : Signature :=
  let r := deriveSalt seed message random
  let digest := messageDigest (publicPart seed) r message (by decide)
  (components seed r (parse digest)).encode

/-- Key consistency, uncached top-root check and pre-release VerifyCore
    check. Ill-sized inputs are excluded by the types. -/
def signInternal (seed : Seed) (key : Bytes 48) (message random : Bytes 32) : Option Signature :=
  if publicSeed key = publicPart seed then
    let r := deriveSalt seed message random
    let digest := messageDigest (publicPart seed) r message (by decide)
    let selected := parse digest
    let sig := (components seed r selected).encode
    if compareRoot (subtreeRoot seed selected.slot 2) (publicRoot key) &&
        compareRoot (reconstruct (publicPart seed) digest sig) (publicRoot key) then
      some sig
    else none
  else none

end SignatureSpec.Signing
