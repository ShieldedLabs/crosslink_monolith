module

public import SignatureLayout
public import ApplicationHash
public import Unrank

/-!
# Raw BLINCS-128 validity for one selected position

This is the application predicate for a 32-byte Crosslink message. It follows
[Verify and VerifyCore](https://github.com/ShieldedLabs/blincs-paper/blob/9823330ce6b0c512a507ab623e3b73f7960134cb/BLINCS_SPEC.tex#L472-L488)
in SLINCS-128[BLAKE3], normative revision 2026-12-10-r2. The caller supplies
an exact verification key, the message to authenticate and the raw signature.
The relation makes no claims about aggregate proofs, signing, execution time,
storage in deployed implementations or cryptographic security.
-/

@[expose] public section
namespace SignatureSpec

def little (bs : List UInt8) : Nat :=
  bs.foldr (fun byte acc => byte.toNat + 256 * acc) 0

theorem little_lt (bs : List UInt8) : little bs < 256 ^ bs.length := by
  unfold little
  induction bs with
  | nil => decide
  | cons b bs ih =>
    have hb : b.toNat < 256 := b.toNat_lt
    rw [List.foldr_cons, List.length_cons, pow_succ]
    omega

/-- The 16 FORS indices and the 30-bit hypertree slot consume bits 0–205. -/
structure Selection where
  leaf : Fin 16 → Fin 2048
  slot : Slot

def parse (digest : Bytes 32) : Selection :=
  let x := little digest.val
  { leaf := fun i => ⟨x / 2 ^ (11 * i.val) % 2048, Nat.mod_lt _ (by decide)⟩
    slot := ⟨x / 2 ^ 176 % 2 ^ 30, Nat.mod_lt _ (by decide)⟩ }

theorem parse_leaf_bit (digest : Bytes 32) (i : Fin 16) (k : Fin 11) :
    ((parse digest).leaf i).val.testBit k.val =
      (little digest.val).testBit (11 * i.val + k.val) := by
  change (little digest.val / 2 ^ (11 * i.val) % 2 ^ 11).testBit k.val = _
  rw [Nat.testBit_mod_two_pow, decide_eq_true k.isLt, Bool.true_and,
    Nat.testBit_div_two_pow, Nat.add_comm]

theorem parse_slot_bit (digest : Bytes 32) (k : Fin 30) :
    (parse digest).slot.val.testBit k.val =
      (little digest.val).testBit (176 + k.val) := by
  change (little digest.val / 2 ^ 176 % 2 ^ 30).testBit k.val = _
  rw [Nat.testBit_mod_two_pow, decide_eq_true k.isLt, Bool.true_and,
    Nat.testBit_div_two_pow, Nat.add_comm]

/-- All structured calls take exactly 32 key bytes and at most one input
    block. The address selects a window of the standard keyed BLAKE3 XOF. -/
def tweak {n : Nat} (p : Bytes 32) (a : Address) (block : Bytes n) (_ : n ≤ 64) : Bytes 32 :=
  ⟨ApplicationHash.xof p.val block.val a.counter, ApplicationHash.xof_length ..⟩

def nodeHash {n : Nat} (p : Bytes 32) (a : Address) (block : Bytes n) (h : n ≤ 64) : Node :=
  field (tweak p a block h) 0 16 (by decide)

/-- The intermediate message hash. The one-chunk generality lets fixtures
    exercise this step separately. The application entry enforces 32 bytes. -/
def messageHash {n : Nat} (p r : Bytes 32) (message : Bytes n) (_ : n ≤ 1024) : Bytes 32 :=
  let key := tweak p .kMsg r (by decide)
  ⟨ApplicationHash.keyed key.val message.val, ApplicationHash.keyed_length ..⟩

def messageDigest {n : Nat} (p r : Bytes 32) (message : Bytes n) (h : n ≤ 1024) : Bytes 32 :=
  tweak p .hMsgFin (messageHash p r message h) (by decide)

/-- Recover one binary tree root from a leaf and its bottom-up siblings.
    A set bit puts the sibling on the left. The parent address uses the
    remaining bits after dropping that bit. -/
def path {h : Nat} (p : Bytes 32) (index : Fin (2 ^ h))
    (address : (k : Fin h) → Fin (2 ^ (h - (k.val + 1))) → Address)
    (sibling : Fin h → Node) (start : Node) : Node :=
  (List.finRange h).foldl (fun y k =>
    let other := sibling k
    let pair := if index.val.testBit k.val then join other y else join y other
    nodeHash p (address k (parentIndex index k)) pair (by decide)) start

/-- One complete level of a quaternary tree. Each parent consumes four
    consecutive nodes, from left to right, in one 64-byte input. -/
def quad (p : Bytes 32) (n : Nat) (address : Fin n → Address)
    (children : Fin (4 * n) → Node) (q : Fin n) : Node :=
  let child := fun i : Fin 4 => children ⟨4 * q.val + i.val, by omega⟩
  let block := join (join (child 0) (child 1)) (join (child 2) (child 3))
  nodeHash p (address q) block (by decide)

def forsTree (p : Bytes 32) (sig : Signature) (j : Slot) (i : Fin 16) (g : Fin 2048) : Node :=
  let y := nodeHash p (.forsLeaf j i g) (Piece.read sig (.fors i 0)) (by decide)
  path (h := 11) p g (fun k u =>
    .forsNode j i ⟨k.val + 1, by omega⟩
      (u.castLE (Nat.pow_le_pow_right (by decide : 0 < 2) (Nat.sub_le 11 _))))
    (fun k => Piece.read sig (.fors i k.succ)) y

def forsRoot (p : Bytes 32) (sig : Signature) (selected : Selection) : Node :=
  let j := selected.slot
  let roots := fun i => forsTree p sig j i (selected.leaf i)
  let level := quad p 4 (fun q => .forsQuad j 0 q) roots
  quad p 1 (fun _ => .forsQuad j 1 0) level 0

/-- The verified combinadic decoder operates on the little-endian node. -/
def stepCounts (d : Node) : Vector (Fin 5) 64 :=
  let x := little d.val
  let ds := FatPointer.Wots.digits x
  have len : ds.length = 64 := (FatPointer.Wots.digits_cost x).1
  Vector.ofFn fun i =>
    have hi : i.val < ds.length := by omega
    ⟨ds[i.val], by
      have h := (FatPointer.Wots.digits_correct x).1.mem_iff.mp (List.getElem_mem hi)
      simp [FatPointer.Wots.buckets] at h
      omega⟩

theorem stepCounts_eq (d : Node) :
    ((List.finRange 64).map fun c => ((stepCounts d).get c).val) =
      FatPointer.Wots.digits (little d.val) := by
  apply List.ext_getElem
  · rw [List.length_map, List.length_finRange, (FatPointer.Wots.digits_cost _).1]
  · intro i hi hj
    rw [List.getElem_map, List.getElem_finRange]
    simp only [stepCounts, Vector.get_ofFn, Fin.val_cast]

theorem stepCounts_recover (d : Node) :
    FatPointer.Wots.recoverDigest ((List.finRange 64).map fun c => ((stepCounts d).get c).val) =
      little d.val := by
  rw [stepCounts_eq]
  apply FatPointer.Wots.digest_roundtrip
  have h := little_lt d.val
  rw [d.property] at h
  exact h

def steps (count : Fin 5) : List (Fin 4) :=
  (List.finRange count.val).map fun j => ⟨4 - count.val + j.val, by omega⟩

theorem steps_exact (count : Fin 5) :
    (steps count).map Fin.val = List.range' (4 - count.val) count.val := by
  apply List.ext_getElem
  · simp [steps]
  · intro i hi hj
    simp [steps, List.getElem_finRange]

/-- Each of the three WOTS-MT verifications performs exactly 89 steps. -/
theorem steps_total (d : Node) :
    ((List.finRange 64).map fun c => (steps ((stepCounts d).get c)).length).sum = 89 := by
  simp only [steps, List.length_map, List.length_finRange, stepCounts_eq]
  rw [(FatPointer.Wots.digits_correct _).1.sum_eq]
  decide

def leafField (j : Slot) (l : Layer) : Fin (2 ^ 14) :=
  (leafAt j l).castLE (Nat.pow_le_pow_right (by decide) (height_bounds l).2)

def wotsKey (p : Bytes 32) (sig : Signature) (j : Slot) (l : Layer) (d : Node) : Node :=
  let tree := treeAt j l
  let leaf := leafField j l
  let counts := stepCounts d
  let endpoint := fun c : Fin 64 =>
    let element := Piece.read sig (.ht l ⟨c.val, by omega⟩)
    (steps (counts.get c)).foldl (fun y step =>
      nodeHash p (.chain l tree leaf c step) y (by decide)) element
  let first := quad p 16 (fun q => .wotsQuad l tree leaf 0 q) endpoint
  let second := quad p 4 (fun q => .wotsQuad l tree leaf 1 (q.castLE (by decide))) first
  quad p 1 (fun _ => .wotsQuad l tree leaf 2 0) second 0

def layerRoot (p : Bytes 32) (sig : Signature) (j : Slot) (l : Layer) (d : Node) : Node :=
  have bound := (height_bounds l).2
  path p (leafAt j l) (fun k u =>
    .htNode l (treeAt j l) ⟨k.val + 1, by omega⟩
      (u.castLE (Nat.pow_le_pow_right (by decide) (by omega))))
    (fun k => Piece.read sig (.ht l ⟨64 + k.val, by omega⟩)) (wotsKey p sig j l d)

/-- VerifyCore's root computation, with the three layers in signing order. -/
def reconstruct (p digest : Bytes 32) (sig : Signature) : Node :=
  let selected := parse digest
  let base := forsRoot p sig selected
  let first := layerRoot p sig selected.slot 0 base
  let second := layerRoot p sig selected.slot 1 first
  layerRoot p sig selected.slot 2 second

def signedRoot (key : Bytes 48) (message : Bytes 32) (sig : Signature) : Node :=
  let p := publicSeed key
  reconstruct p (messageDigest p (salt sig) message (by decide)) sig

/-- Fold over all 16 positions. This describes the comparison in the model.
    No timing property of compiled code is assumed or inferred. -/
def compareRoot (a b : Node) : Bool :=
  (List.finRange 16).foldl (fun ok i =>
    (a.val.getD i.val 0 == b.val.getD i.val 0) && ok) true

private theorem comparison (a b : Node) (xs : List (Fin 16)) (init : Bool) :
    xs.foldl (fun ok i => (a.val.getD i.val 0 == b.val.getD i.val 0) && ok) init = true ↔
    init = true ∧ ∀ i ∈ xs, a.val.getD i.val 0 = b.val.getD i.val 0 := by
  induction xs generalizing init with
  | nil => simp
  | cons i xs ih =>
    rw [List.foldl_cons, ih, Bool.and_eq_true, beq_iff_eq, List.forall_mem_cons]
    exact ⟨fun ⟨⟨e, ok⟩, es⟩ => ⟨ok, e, es⟩, fun ⟨ok, e, es⟩ => ⟨⟨e, ok⟩, es⟩⟩

theorem compareRoot_iff (a b : Node) : compareRoot a b = true ↔ a = b := by
  simp only [compareRoot, comparison, List.mem_finRange, true_implies, true_and]
  constructor
  · intro h
    apply Subtype.ext
    apply List.ext_getElem (a.property.trans b.property.symm)
    intro i hi hj
    have eq := h ⟨i, by simpa only [a.property] using hi⟩
    simpa only [List.getD_eq_getElem?_getD, List.getElem?_eq_getElem hi,
      List.getElem?_eq_getElem hj, Option.getD_some] using eq
  · rintro rfl i
    rfl

/-- Verify one raw signature on the 32-byte application message. -/
def valid (key message signature : List UInt8) : Bool :=
  if h : key.length = 48 ∧ message.length = 32 ∧ signature.length = 6656 then
    let pk : Bytes 48 := ⟨key, h.1⟩
    compareRoot (signedRoot pk ⟨message, h.2.1⟩ ⟨signature, h.2.2⟩) (publicRoot pk)
  else false

/-- The application accepts precisely the fixed-width triples whose
    reconstructed root equals the final 16 bytes of the supplied key. -/
theorem valid_iff (key message signature : List UInt8) :
    valid key message signature = true ↔
      ∃ (hk : key.length = 48) (hm : message.length = 32) (hs : signature.length = 6656),
        signedRoot ⟨key, hk⟩ ⟨message, hm⟩ ⟨signature, hs⟩ = publicRoot ⟨key, hk⟩ := by
  unfold valid
  split
  · rename_i h
    rw [compareRoot_iff]
    exact ⟨fun ok => ⟨h.1, h.2.1, h.2.2, ok⟩, fun ⟨_, _, _, ok⟩ => ok⟩
  · rename_i h
    exact ⟨fun no => by contradiction, fun ⟨hk, hm, hs, _⟩ => (h ⟨hk, hm, hs⟩).elim⟩

theorem valid_lengths {key message signature : List UInt8}
    (ok : valid key message signature = true) :
    key.length = 48 ∧ message.length = 32 ∧ signature.length = 6656 := by
  obtain ⟨hk, hm, hs, _⟩ := (valid_iff key message signature).mp ok
  exact ⟨hk, hm, hs⟩

end SignatureSpec
