module

public import ApplicationTrace

/-!
# Every BLAKE3 call needed by one BLINCS-128 application signature

This is an independent expansion into ordered compression requests. A plan
sees the 32-byte vote identity, one 48-byte key and one raw 6,656-byte
signature. The result of checking a disclosed plan will be related to
`FlatSpec.Signed`. There is no proof-system transcript in this file.
-/

@[expose] public section
namespace SignatureTrace
open SignatureSpec HashTranscript

def issue {n : Nat} (p : Bytes 32) (a : Address) (data : Bytes n) (size : n ≤ 64) :
    Plan (Bytes 32) :=
  ApplicationTrace.keyed p data a.counter size a.counter_bounds.2.1

theorem issue_eval {n : Nat} (p : Bytes 32) (a : Address) (data : Bytes n) (size) :
    (issue p a data size).eval = tweak p a data size :=
  Subtype.ext (ApplicationTrace.keyed_eval ..)

def node {n : Nat} (p : Bytes 32) (a : Address) (data : Bytes n) (size : n ≤ 64) : Plan Node :=
  (issue p a data size).map fun answer => field answer 0 16 (by decide)

theorem node_eval {n : Nat} (p : Bytes 32) (a : Address) (data : Bytes n) (size) :
    (node p a data size).eval = nodeHash p a data size := by
  rw [node, Plan.eval_map, issue_eval]
  rfl

theorem node_cost {n : Nat} (p : Bytes 32) (a : Address) (data : Bytes n) (size) :
    (node p a data size).cost = 1 := rfl

/-- The four initial calls. Bind the vote to the complete key, derive the
    message key, hash the application message and select the digest. -/
def selectDigest (id : Bytes 32) (key : Bytes 48) (sig : Signature) : Plan (Bytes 32) :=
  let p := publicSeed key
  (ApplicationTrace.keyed id key 0 (by decide) (by decide)).bind fun msg =>
    (issue p .kMsg (salt sig) (by decide)).bind fun key' =>
      (ApplicationTrace.keyed key' msg 0 (by decide) (by decide)).bind fun inner =>
        issue p .hMsgFin inner (by decide)

theorem selectDigest_eval (v : FlatSpec.Vote) (key : Bytes 48) (sig : Signature) :
    (selectDigest v.identity key sig).eval =
      messageDigest (publicSeed key) (salt sig) (v.message key) (by decide) := by
  simp only [selectDigest, Plan.eval_bind, issue_eval]
  have first : (ApplicationTrace.keyed v.identity key 0 (by decide) (by decide)).eval =
      v.message key := Subtype.ext (ApplicationTrace.keyed_eval ..)
  have inner (p r msg : Bytes 32) :
      (ApplicationTrace.keyed (tweak p .kMsg r (by decide)) msg 0 (by decide) (by decide)).eval =
      messageHash p r msg (by decide) := Subtype.ext (ApplicationTrace.keyed_eval ..)
  rw [first, inner]
  rfl

theorem selectDigest_cost (id : Bytes 32) (key : Bytes 48) (sig : Signature) :
    (selectDigest id key sig).cost = 4 := by
  simp only [selectDigest, Plan.cost_bind, issue, ApplicationTrace.keyed_cost]

def climb {h : Nat} (p : Bytes 32) (index : Fin (2 ^ h))
    (address : (k : Fin h) → Fin (2 ^ (h - (k.val + 1))) → Address)
    (sibling : Fin h → Node) (start : Node) : Plan Node :=
  Plan.fold (fun y k =>
    let pair := if index.val.testBit k.val then join (sibling k) y else join y (sibling k)
    node p (address k (parentIndex index k)) pair (by decide)) start (List.finRange h)

theorem climb_eval {h : Nat} (p : Bytes 32) (index : Fin (2 ^ h)) (address sibling start) :
    (climb p index address sibling start).eval = path p index address sibling start := by
  simp only [climb, Plan.eval_fold, node_eval, path]

theorem climb_cost {h : Nat} (p : Bytes 32) (index : Fin (2 ^ h)) (address sibling start) :
    (climb p index address sibling start).cost = h := by
  rw [climb, Plan.cost_fold _ _ _ (by intros; rfl), List.length_finRange]

/-- Expand the whole quaternary level in index order, one call per parent. -/
def level (p : Bytes 32) (n : Nat) (address : Fin n → Address)
    (children : Fin (4 * n) → Node) : Plan (Fin n → Node) :=
  Plan.table fun q =>
    let child := fun i : Fin 4 => children ⟨4 * q.val + i.val, by omega⟩
    node p (address q) (join (join (child 0) (child 1)) (join (child 2) (child 3))) (by decide)

theorem level_eval (p : Bytes 32) (n : Nat) (address children) :
    (level p n address children).eval = quad p n address children := by
  simp only [level, Plan.eval_table, node_eval]
  rfl

theorem level_cost (p : Bytes 32) (n : Nat) (address children) :
    (level p n address children).cost = n := by
  rw [level, Plan.cost_uniform (fixed := 1) _ (by intros; rfl), Nat.mul_one]

def oneTree (p : Bytes 32) (sig : Signature) (j : Slot) (i : Fin 16) (g : Fin 2048) :
    Plan Node :=
  (node p (.forsLeaf j i g) (Piece.read sig (.fors i 0)) (by decide)).bind fun leaf =>
    climb (h := 11) p g (fun k u =>
      .forsNode j i ⟨k.val + 1, by omega⟩
        (u.castLE (Nat.pow_le_pow_right (by decide : 0 < 2) (Nat.sub_le 11 _))))
      (fun k => Piece.read sig (.fors i k.succ)) leaf

theorem oneTree_eval (p : Bytes 32) (sig : Signature) (j : Slot) (i : Fin 16) (g : Fin 2048) :
    (oneTree p sig j i g).eval = forsTree p sig j i g := by
  rw [oneTree, Plan.eval_bind, node_eval, climb_eval]
  rfl

theorem oneTree_cost (p : Bytes 32) (sig : Signature) (j : Slot) (i : Fin 16) (g : Fin 2048) :
    (oneTree p sig j i g).cost = 12 := by
  rw [oneTree, Plan.cost_bind, node_cost, climb_cost]

def forest (p : Bytes 32) (sig : Signature) (sel : Selection) : Plan Node :=
  let j := sel.slot
  (Plan.table fun i => oneTree p sig j i (sel.leaf i)).bind fun leaves =>
    (level p 4 (fun q => .forsQuad j 0 q) leaves).bind fun lower =>
      (level p 1 (fun _ => .forsQuad j 1 0) lower).map fun roots => roots 0

theorem forest_eval (p : Bytes 32) (sig : Signature) (sel : Selection) :
    (forest p sig sel).eval = forsRoot p sig sel := by
  simp only [forest, Plan.eval_bind, Plan.eval_table, oneTree_eval, level_eval, Plan.eval_map]
  rfl

theorem forest_cost (p : Bytes 32) (sig : Signature) (sel : Selection) :
    (forest p sig sel).cost = 197 := by
  simp only [forest, Plan.cost_bind, Plan.cost_map, level_cost]
  rw [Plan.cost_uniform (fixed := 12) _ (by intros; exact oneTree_cost ..)]

def chains (p : Bytes 32) (sig : Signature) (j : Slot) (l : Layer) (d : Node) :
    Plan (Fin 64 → Node) :=
  let tree := treeAt j l
  let leaf := leafField j l
  Plan.table fun c =>
    let element := Piece.read sig (.ht l ⟨c.val, by omega⟩)
    Plan.fold (fun y step => node p (.chain l tree leaf c step) y (by decide))
      element (steps ((stepCounts d).get c))

theorem chains_cost (p : Bytes 32) (sig : Signature) (j : Slot) (l : Layer) (d : Node) :
    (chains p sig j l d).cost = 89 := by
  have cost := steps_total d
  rw [← List.ofFn_eq_map, List.sum_ofFn] at cost
  simp only [chains, Plan.cost_table]
  apply Eq.trans _ cost
  refine Finset.sum_congr rfl fun i _ => ?_
  exact Plan.cost_fold _ _ _ (by intros; rfl)

def wots (p : Bytes 32) (sig : Signature) (j : Slot) (l : Layer) (d : Node) : Plan Node :=
  let tree := treeAt j l
  let leaf := leafField j l
  (chains p sig j l d).bind fun ends =>
    (level p 16 (fun q => .wotsQuad l tree leaf 0 q) ends).bind fun first =>
    (level p 4 (fun q => .wotsQuad l tree leaf 1 (q.castLE (by decide))) first).bind fun second =>
    (level p 1 (fun _ => .wotsQuad l tree leaf 2 0) second).map fun root => root 0

theorem wots_eval (p : Bytes 32) (sig : Signature) (j : Slot) (l : Layer) (d : Node) :
    (wots p sig j l d).eval = wotsKey p sig j l d := by
  simp only [wots, Plan.eval_bind, Plan.eval_map, chains, Plan.eval_table, Plan.eval_fold,
    node_eval, level_eval]
  rfl

theorem wots_cost (p : Bytes 32) (sig : Signature) (j : Slot) (l : Layer) (d : Node) :
    (wots p sig j l d).cost = 110 := by
  simp only [wots, Plan.cost_bind, Plan.cost_map, chains_cost, level_cost]

def layer (p : Bytes 32) (sig : Signature) (j : Slot) (l : Layer) (d : Node) : Plan Node :=
  have bound := (height_bounds l).2
  (wots p sig j l d).bind fun leaf =>
    climb p (leafAt j l) (fun k u =>
      .htNode l (treeAt j l) ⟨k.val + 1, by omega⟩
        (u.castLE (Nat.pow_le_pow_right (by decide) (by omega))))
      (fun k => Piece.read sig (.ht l ⟨64 + k.val, by omega⟩)) leaf

theorem layer_eval (p : Bytes 32) (sig : Signature) (j : Slot) (l : Layer) (d : Node) :
    (layer p sig j l d).eval = layerRoot p sig j l d := by
  simp only [layer, Plan.eval_bind, wots_eval, climb_eval]
  rfl

theorem layer_cost (p : Bytes 32) (sig : Signature) (j : Slot) (l : Layer) (d : Node) :
    (layer p sig j l d).cost = 110 + height l := by
  simp only [layer, Plan.cost_bind, wots_cost, climb_cost]

def program (id : Bytes 32) (key : Bytes 48) (sig : Signature) : Plan Node :=
  let p := publicSeed key
  (selectDigest id key sig).bind fun digest =>
    let sel := parse digest
    (forest p sig sel).bind fun root =>
    (layer p sig sel.slot 0 root).bind fun first =>
    (layer p sig sel.slot 1 first).bind fun second =>
    layer p sig sel.slot 2 second

theorem program_eval (v : FlatSpec.Vote) (key : Bytes 48) (sig : Signature) :
    (program v.identity key sig).eval = signedRoot key (v.message key) sig := by
  simp only [program, Plan.eval_bind, selectDigest_eval, forest_eval, layer_eval]
  rfl

/-- Four initial calls, 197 forest calls, 330 WOTS-MT calls and 30
    hypertree siblings. The vote identity and roster hashing are separate. -/
theorem cost (id : Bytes 32) (key : Bytes 48) (sig : Signature) :
    (program id key sig).cost = 561 := by
  simp only [program, Plan.cost_bind, selectDigest_cost, forest_cost, layer_cost]
  rfl

theorem checks_iff (v : FlatSpec.Vote) (key : Bytes 48) (sig : Signature) (rs : List Row) :
    (program v.identity key sig).Checks rs (publicRoot key) ↔
      rs = (program v.identity key sig).rows ∧ FlatSpec.Signed v key sig := by
  rw [Plan.checks_iff, program_eval, FlatSpec.Signed, eq_comm (a := publicRoot key)]

theorem exact_length {id : Bytes 32} {key : Bytes 48} {sig : Signature} {rs : List Row}
    (h : (program id key sig).Checks rs (publicRoot key)) : rs.length = 561 :=
  (Plan.length_of_checks h).trans (cost ..)

end SignatureTrace
