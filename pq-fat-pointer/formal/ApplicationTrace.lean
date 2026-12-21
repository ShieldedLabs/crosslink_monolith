module

public import HashTranscript
public import RosterCommitment

/-!
# Compression plans for the application domains

This reference expansion puts flags, block boundaries, counter words,
padding and call order on the record. The three constant domain keys are
computed once in this plan. A production implementation may precompute them.
-/

@[expose] public section
namespace ApplicationTrace
open HashTranscript
open FatPointer.Blake3
open ApplicationHash

/-- One compression using byte-exact, bounded public control words. -/
def request (cv : Digest) (data : List UInt8) (offset : Nat) (flags : Word)
    (_size : data.length ≤ 64) (_window : offset < 2^58) : Plan Digest :=
  .ask { key := cv
         message := words 16 data
         control := #v[BitVec.ofNat 32 offset, BitVec.ofNat 32 (offset >>> 32),
                       BitVec.ofNat 32 data.length, flags] } .done

theorem eval_request (cv : Digest) (data : List UInt8) (offset : Nat) (flags : Word)
    (size window) :
    (request cv data offset flags size window).eval = compressBlock cv data offset flags := rfl

theorem cost_request (cv : Digest) (data : List UInt8) (offset : Nat) (flags : Word)
    (size window) : (request cv data offset flags size window).cost = 1 := rfl

/-- These are the exact 32 bytes returned at the application boundary. -/
def bytes (x : Digest) : FlatSpec.Digest := ⟨digestBytes x, digestBytes_length x⟩

/-- KEYED_HASH, CHUNK_START, CHUNK_END and ROOT. This is also the single
    operation used for each keyed signature node with a nonzero counter. -/
def keyed {n : Nat} (p : FlatSpec.Digest) (data : FlatSpec.Octets n) (offset : Nat)
    (size : n ≤ 64) (window : offset < 2^58) : Plan FlatSpec.Digest :=
  (request (words 8 p.val) data.val offset 27 (data.property.symm ▸ size) window).map bytes

theorem keyed_eval {n : Nat} (p : FlatSpec.Digest) (data : FlatSpec.Octets n) (offset : Nat)
    (size window) :
    (keyed p data offset size window).eval.val = xof p.val data.val offset := by
  rw [xof_eq_compress _ _ _ (data.property.symm ▸ size)]
  rfl

theorem keyed_cost {n : Nat} (p : FlatSpec.Digest) (data : FlatSpec.Octets n) (offset : Nat)
    (size window) : (keyed p data offset size window).cost = 1 := rfl

def context (domain : FlatSpec.Bytes) (h : domain.length ≤ 64) : Plan Digest :=
  request iv domain 0 43 h (by decide)

private theorem single (cv : Digest) (mode : Word) (input : FlatSpec.Bytes)
    (length : input.length ≤ 64) :
    chunk cv mode input 0 = compressBlock cv input 0 (mode ||| 1 ||| 2 ||| 8) := by
  have one : (input.length - 1) / 64 = 0 := by omega
  simp only [chunk, one, List.range_zero, List.foldl_nil, Nat.mul_zero, List.drop_zero, ite_true]

theorem eval_context (domain : FlatSpec.Bytes) (h) :
    (context domain h).eval = chunk iv 32 domain 0 := by
  rw [single _ _ _ h]
  rfl

theorem domains :
    FlatSpec.voteDomain.length = 42 ∧ FlatSpec.leafDomain.length = 45 ∧
    FlatSpec.branchDomain.length = 45 ∧ FlatSpec.leafDomain ≠ FlatSpec.branchDomain := by
  simp [FlatSpec.voteDomain, FlatSpec.leafDomain, FlatSpec.branchDomain]
  decide +kernel

def voteKey := context FlatSpec.voteDomain (by rw [domains.1]; decide)
def leafKey := context FlatSpec.leafDomain (by rw [domains.2.1]; decide)
def branchKey := context FlatSpec.branchDomain (by rw [domains.2.2.1]; decide)

/-- The first block is the namespace and vote hash. The 12-byte second
    block contains the little-endian height and round. -/
def identity (v : FlatSpec.Vote) : Plan FlatSpec.Digest :=
  let input := FlatSpec.voteWire v
  voteKey.bind fun key =>
    (request key (input.val.take 64) 0 65 (by simp) (by decide)).bind fun cv =>
    (request cv (input.val.drop 64) 0 74
      (by rw [List.length_drop, input.property]; decide) (by decide)).map bytes

theorem identity_eval (v : FlatSpec.Vote) : (identity v).eval = v.identity := by
  apply Subtype.ext
  simp only [identity, Plan.eval_bind, Plan.eval_map, voteKey, eval_context, eval_request,
    bytes, FlatSpec.Vote.identity, derive]
  generalize chunk iv 32 FlatSpec.voteDomain 0 = key
  let input := FlatSpec.voteWire v
  have two : ((FlatSpec.voteWire v).val.length - 1) / 64 = 1 := by
    rw [(FlatSpec.voteWire v).property]
  unfold chunk
  simp only [two, List.range_succ, List.range_zero, List.foldl_append, List.foldl_nil,
    List.foldl_cons, Nat.mul_zero, List.drop_zero, Nat.mul_one, ite_true]
  rfl

theorem identity_cost (v : FlatSpec.Vote) : (identity v).cost = 3 := by
  simp only [identity, Plan.cost_bind, Plan.cost_map, voteKey, context, cost_request]

def material (cv : Digest) (input : FlatSpec.Bytes) (h : input.length ≤ 64) :
    Plan FlatSpec.Digest :=
  (request cv input 0 75 h (by decide)).map bytes

theorem material_eval (domain input : FlatSpec.Bytes) (hd hi) :
    (material (context domain hd).eval input hi).eval.val = derive domain input := by
  rw [material, Plan.eval_map, eval_context, derive, single _ _ _ hi]
  rfl

/-- Tree expansion with already calculated domain keys. A padding leaf
    contributes the all-zero digest and no hash query. -/
def tree {n : Nat} (r : Fin n → FlatSpec.Member) (leaf parent : Digest) :
    Nat → Nat → Plan FlatSpec.Digest
  | 0, k =>
    if h : k < n then
      material leaf (r ⟨k, h⟩).leafInput (by rw [FlatSpec.Member.leafInput_length]; decide)
    else .done FlatSpec.padding
  | d+1, k =>
    (tree r leaf parent d k).bind fun l =>
    (tree r leaf parent d (k + 2^d)).bind fun right =>
    material parent (l.val ++ right.val)
      (by rw [List.length_append, l.property, right.property])

theorem tree_eval {n : Nat} (r : Fin n → FlatSpec.Member) (d k : Nat) :
    (tree r leafKey.eval branchKey.eval d k).eval = FlatSpec.subtree r d k := by
  induction d generalizing k with
  | zero =>
    rw [tree, FlatSpec.subtree]
    split
    · exact Subtype.ext (material_eval ..)
    · rfl
  | succ d ih =>
    simp only [tree, Plan.eval_bind, ih, FlatSpec.subtree]
    exact Subtype.ext (material_eval ..)

theorem tree_cost {n : Nat} (r : Fin n → FlatSpec.Member) (leaf parent : Digest) (d k : Nat) :
    (tree r leaf parent d k).cost = min (2^d) (n - k) + (2^d - 1) := by
  induction d generalizing k with
  | zero =>
    rw [tree]
    split <;> simp only [material, Plan.cost_map, cost_request, Plan.cost_done] <;> omega
  | succ d ih =>
    simp only [tree, Plan.cost_bind, ih, material, Plan.cost_map, cost_request, pow_succ]
    have := Nat.two_pow_pos d
    omega

def roster {n : Nat} (r : Fin n → FlatSpec.Member) : Plan FlatSpec.Digest :=
  leafKey.bind fun leaf => branchKey.bind fun node => tree r leaf node (Nat.clog 2 n) 0

theorem roster_eval {n : Nat} (r : Fin n → FlatSpec.Member) :
    (roster r).eval = FlatSpec.rosterDigest r := by
  rw [roster, Plan.eval_bind, Plan.eval_bind, tree_eval]
  rfl

theorem roster_cost {n : Nat} (r : Fin n → FlatSpec.Member) :
    (roster r).cost = 2 + n + (2^Nat.clog 2 n - 1) := by
  simp only [roster, Plan.cost_bind, tree_cost, branchKey, leafKey, context, cost_request]
  have := Nat.le_pow_clog (by decide : 1 < 2) n
  omega

end ApplicationTrace
