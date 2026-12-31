module
public import MerklePaths

/-! Expand a saved traversal into conventional paths. Every original
    query reaches the same checked root, including repeated queries. -/
@[expose] public section
namespace Compact.Portable.MerkleFrontier
open FlatSpec
set_option maxHeartbeats 1200000

/-- Lists of ordered pairs generated from the current nodes at each
    level. The top frontier is kept separate from the saved levels. -/
inductive History (hash : Bytes → Bytes) :
    Nat → List Node → List Node → List (List Node) → Prop
  | root (xs : List Node) : History hash 0 xs xs []
  | step {d : Nat} {xs top : List Node} {pairs : List Branch} {levels : List (List Node)}
      (filled : List.Forall₂ Fills (scan xs) pairs)
      (higher : History hash d (pairs.map (compress hash)) top levels) :
      History hash (d+1) xs top (pairs.flatMap entries :: levels)

theorem history_length {hash : Bytes → Bytes} {d : Nat} {xs top levels}
    (h : History hash d xs top levels) : levels.length = d := by
  induction h with
  | root => rfl
  | step _ _ ih => simp [ih]

theorem higher_keys (hash : Bytes → Bytes) {xs : List Node} {pairs : List Branch}
    (filled : List.Forall₂ Fills (scan xs) pairs) :
    indices (pairs.map (compress hash)) = parentKeys xs := by
  simpa [indices, parentKeys, compress, Function.comp_def] using filled_keys filled

theorem history_top {hash : Bytes → Bytes} {d : Nat} {xs top levels}
    (h : History hash d xs top levels) (start : Frontier d xs) :
    Frontier 0 top := by
  induction h with
  | root => exact start
  | step filled _ ih => exact ih (next start (higher_keys hash filled))

/-- Every binary-search lookup needed for every repeated query is in
    the strictly ordered table for its height. -/
theorem covered {hash : Bytes → Bytes} {d : Nat} {xs top levels}
    (h : History hash d xs top levels) (start : Frontier d xs)
    (q : Nat) (hq : q ∈ indices xs) (k : Nat) (hk : k < levels.length) :
    Sorted levels[k] ∧ ((q >>> k) ^^^ 1) ∈ indices levels[k] := by
  induction h generalizing q k with
  | root => simp at hk
  | @step d xs top pairs levels filled higher ih =>
    cases k with
    | zero =>
      have here := stored xs pairs start.strict (filled_keys filled)
      simpa using And.intro here.1 (here.2 q hq).2
    | succ k =>
      have eq := higher_keys hash filled
      have mem : q/2 ∈ indices (pairs.map (compress hash)) := by
        rw [eq]
        exact (parent_mem ..).mpr ⟨q,hq,rfl⟩
      have step := ih (next start eq) (q/2) mem k (by simpa using hk)
      have shift : q >>> (k+1) = (q/2) >>> k := by
        rw [Nat.add_comm, Nat.shiftRight_add, Nat.shiftRight_eq_div_pow q 1, pow_one]
      simpa [shift] using step

private theorem pick_eq {table : List Node} (ordered : Sorted table)
    (i : Nat) (x : Bytes) (h : (i,x) ∈ table) : pick table i = x := by
  have nd : (indices table).Nodup := ((sorted_iff _).mp ordered).imp (fun lt => ne_of_lt lt)
  simp [pick, lookup_eq_of_mem nd h]

/-- Both child orientations give the same intended parent. -/
theorem recombine (hash : Bytes → Bytes) (pairs : List Branch)
    (order : Sorted (pairs.flatMap entries)) (q : Nat) (x : Bytes)
    (here : (q,x) ∈ pairs.flatMap entries) :
    compress hash (orderPair q x (pick (pairs.flatMap entries) (q ^^^ 1))) ∈
      pairs.map (compress hash) := by
  obtain ⟨⟨i,a,b⟩,mem,child⟩ := List.mem_flatMap.mp here
  apply List.mem_map.mpr
  refine ⟨⟨i,a,b⟩,mem,?_⟩
  have left : (2*i,a) ∈ pairs.flatMap entries :=
    List.mem_flatMap.mpr ⟨_,mem,by simp [entries]⟩
  have right : (2*i+1,b) ∈ pairs.flatMap entries :=
    List.mem_flatMap.mpr ⟨_,mem,by simp [entries]⟩
  simp only [entries,List.mem_cons,List.not_mem_nil,or_false] at child
  rcases child with eq|eq
  · cases eq
    rw [peer, ite_eq_left (by omega), pick_eq order _ _ right, orderPair,
      ite_eq_left (by simp), show 2*i/2 = i by omega]
  · cases eq
    rw [peer, ite_eq_right (by omega), Nat.add_sub_cancel, pick_eq order _ _ left,
      orderPair, ite_eq_right (by simp), show (2*i+1)/2 = i by omega]

def climb (hash : Bytes → Bytes) : Nat → Bytes → List Bytes → Bytes
  | _, x, [] => x
  | q, x, y :: ys => climb hash (q/2) (compress hash (orderPair q x y)).2 ys

theorem climb_mem {hash : Bytes → Bytes} {d : Nat} {xs top levels}
    (h : History hash d xs top levels) (start : Frontier d xs)
    (q : Nat) (x : Bytes) (here : (q,x) ∈ xs) :
    (0,climb hash q x (siblings levels q)) ∈ top := by
  induction h generalizing q x with
  | root xs =>
    have lt := start.inside q (List.mem_map.mpr ⟨_,here,rfl⟩)
    rw [show q = 0 by simpa using lt] at here
    exact here
  | @step d xs top pairs levels filled higher ih =>
    have ord := (stored xs pairs start.strict (filled_keys filled)).1
    have up := recombine hash pairs ord q x (saved xs pairs filled _ here)
    rw [siblings_cons, climb]
    apply ih (next start (higher_keys hash filled))
    rw [compress_order] at up ⊢
    exact up

/-- Full per-occurrence path correctness over the shared traversal. The
    two hash domains are the exact functions from the independent reader.
    No collision hypothesis is needed for this evaluation equality. -/
theorem authentic (d words width : Nat) (wide : Bool) (rows : List Node)
    (levels : List (List Node)) (qs : List Nat) (root : Bytes)
    (padding : width = if wide then 64 else words) (fits : words ≤ width)
    (size : ∀ a ∈ rows, a.2.length = 8*words)
    (keys : indices rows = positions qs)
    (nonempty : qs ≠ []) (inside : ∀ i ∈ qs, i < 2^d)
    (h : History parentHash d (rows.map (image wide words)) [(0,root)] levels) :
    ∀ p ∈ paths words width rows levels qs,
      p.leafIndex < 2^d ∧ p.leaf.length = width ∧ p.siblings.length = d ∧
      climb parentHash p.leafIndex (FlatProtocol.Hash.hash "WHIR/leaf" (encodeWords p.leaf))
        p.siblings = root := by
  intro p hp
  obtain ⟨q,hq,rfl⟩ := List.mem_map.mp hp
  have member := chosen (selected keys nonempty inside).strict
    (show q ∈ indices rows by rw [keys, mem_positions]; exact hq)
  have full := padded_exact words width wide _ (size _ member) padding fits
  have start : Frontier d (rows.map (image wide words)) := by
    apply selected _ nonempty inside
    simpa [indices,image,Function.comp_def] using keys
  have valid := climb_mem h start q
    (FlatProtocol.Hash.hash "WHIR/leaf" (padded wide words (pick rows q)))
    (List.mem_map.mpr ⟨_,member,rfl⟩)
  refine ⟨inside q hq,full.1,(siblings_length levels q).trans (history_length h),?_⟩
  simpa [full.2] using valid

end Compact.Portable.MerkleFrontier
