module

public import SignatureSigning

/-!
# Honest BLINCS signature correctness for the application message

The generated root is fixed before the message and signing randomness are
chosen. The witnesses below are the bytes produced by the uncached internal
algorithm. No assumptions about the cryptographic strength of a primitive
are needed for this functional result.
-/

@[expose] public section
namespace SignatureSpec.Signing

theorem forest_path (seed : Seed) (r : Bytes 32) (selected : Selection) (i : Fin 16) :
    forsTree (publicPart seed) (components seed r selected).encode
        selected.slot i (selected.leaf i) =
      (forestTree seed selected.slot i).root := by
  simp only [forsTree, Components.read_disclosed, Components.read_forestPath]
  exact (forestTree seed selected.slot i).path_root (selected.leaf i)

theorem forest_correct (seed : Seed) (r : Bytes 32) (selected : Selection) :
    forsRoot (publicPart seed) (components seed r selected).encode selected =
      forestValue seed selected.slot := by
  simp only [forsRoot, forest_path, forestValue]

/-- Each genuine 64-chain disclosure recovers the leaf used in the subtree.
    Each path from that leaf recovers the root supplied to the next layer. -/
theorem layer_correct (seed : Seed) (r : Bytes 32) (selected : Selection) (l : Layer) :
    layerRoot (publicPart seed) (components seed r selected).encode selected.slot l
        ((inputs seed selected.slot).get l) =
      subtreeRoot seed selected.slot l := by
  have wots := wots_correct seed (components seed r selected).encode selected.slot l
    ((inputs seed selected.slot).get l) (by
      intro c
      simp only [Components.read_chain, components])
  simp only [layerRoot, wots, Components.read_layerPath]
  exact (layerTree seed l (treeAt selected.slot l)).path_root (leafAt selected.slot l)

/-- The verification computation recovers the same top root for every
    selection derived from the public digest. -/
theorem reconstruct_correct (seed : Seed) (r digest : Bytes 32) :
    reconstruct (publicPart seed) digest (components seed r (parse digest)).encode =
      publicRoot (keyGen seed) := by
  let sel := parse digest
  let j := sel.slot
  let sig := (components seed r sel).encode
  have first : layerRoot (publicPart seed) sig j 0 (forestValue seed j) =
      subtreeRoot seed j 0 := layer_correct seed r sel 0
  have second : layerRoot (publicPart seed) sig j 1 (subtreeRoot seed j 0) =
      subtreeRoot seed j 1 := layer_correct seed r sel 1
  have last : layerRoot (publicPart seed) sig j 2 (subtreeRoot seed j 1) =
      subtreeRoot seed j 2 := layer_correct seed r sel 2
  unfold reconstruct
  dsimp only
  rw [forest_correct, first, second, last, top_root]

theorem salt_signature (seed : Seed) (message random : Bytes 32) :
    salt (signature seed message random) = deriveSalt seed message random :=
  Components.salt_encode _

/-- Functional correctness on the exact bytes accepted by the existing
    application predicate, with no randomness or key-quality premises. -/
theorem signature_correct (seed : Seed) (message random : Bytes 32) :
    signedRoot (keyGen seed) message (signature seed message random) =
      publicRoot (keyGen seed) := by
  rw [signedRoot, (key_parts seed).1, salt_signature]
  exact reconstruct_correct seed (deriveSalt seed message random)
    (messageDigest (publicPart seed) (deriveSalt seed message random) message (by decide))

theorem valid_signature (seed : Seed) (message random : Bytes 32) :
    valid (keyGen seed).val message.val (signature seed message random).val = true := by
  apply (valid_iff ..).mpr
  exact ⟨(keyGen seed).property, message.property, (signature seed message random).property,
    signature_correct seed message random⟩

/-- Neither the key and root checks nor the final self-check can reject
    correctly generated material in this deterministic model. -/
theorem signInternal_success (seed : Seed) (message random : Bytes 32) :
    signInternal seed (keyGen seed) message random = some (signature seed message random) := by
  simp only [signInternal, signature, (key_parts seed).1, top_root, reconstruct_correct,
    Bool.and_eq_true, compareRoot_iff, and_self, ite_true]

/-- For any fixed keypair material, a single verification key works for
    every application message and every supplied signing randomizer. -/
theorem honest_key (secret p : Bytes 32) :
    ∃ key : Bytes 48, publicSeed key = p ∧
      ∀ message random : Bytes 32, ∃ sig : Signature,
        signInternal (join secret p) key message random = some sig ∧
        valid key.val message.val sig.val = true := by
  let seed := join secret p
  refine ⟨keyGen seed, (key_parts seed).1.trans (seed_parts secret p).2, ?_⟩
  intro message random
  exact ⟨signature seed message random, signInternal_success seed message random,
    valid_signature seed message random⟩

/-- Convenient projection for application-level non-vacuity. -/
theorem key_for_seed (secret p random : Bytes 32) :
    ∃ key : Bytes 48, publicSeed key = p ∧
      ∀ message : Bytes 32, ∃ sig : Signature, signedRoot key message sig = publicRoot key := by
  let seed := join secret p
  refine ⟨keyGen seed, (key_parts seed).1.trans (seed_parts secret p).2, ?_⟩
  intro message
  exact ⟨signature seed message random, signature_correct seed message random⟩

end SignatureSpec.Signing
