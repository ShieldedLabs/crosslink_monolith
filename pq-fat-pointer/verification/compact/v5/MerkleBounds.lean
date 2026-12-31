module
import all Init.Control.State
import all Init.Control.Option
import all PhysicalTape
public import MerkleSize
public import MerkleRoute

/-! Derive representability of the complete returned path vector and
    the saved level tables from a successful checked read. -/
@[expose] public section
namespace Compact.Portable.MerkleFrontier
open FlatSpec FlatProtocol PhysicalTape

set_option maxHeartbeats 1500000

private theorem dedup_size (xs : List Nat) : xs.eraseDups.length ≤ xs.length := by
  match xs with
  | [] => simp
  | _ :: xs =>
    rw [List.eraseDups_cons,List.length_cons,List.length_cons]
    exact Nat.succ_le_succ ((dedup_size _).trans (List.length_filter_le ..))
termination_by xs.length
decreasing_by exact Nat.lt_succ_of_le (List.length_filter_le ..)

theorem position_count (qs : List Nat) : (positions qs).length ≤ qs.length := by
  unfold positions
  exact (dedup_size _).trans (List.length_mergeSort _).le

theorem leaf_bound (words width : Nat) (row : Bytes) :
    ∀ w ∈ leafWords words width row, w < 2^64 := by
  rw [leafWords,List.forall_mem_append]
  constructor
  · intro w h
    have eq : w = 0 := (List.mem_replicate.mp h).2
    rw [eq]
    decide
  · induction words generalizing row with
    | zero => simp [unpack]
    | succ n ih =>
      rw [unpack,List.forall_mem_cons]
      refine ⟨?_,ih _⟩
      change RosterSpec.read row 0 8 < 2^64
      rw [PilotBridge.read_eight, Pilot.u64]
      have := RustPilot.u32_lt row 0
      have := RustPilot.u32_lt row (0+4)
      omega

theorem sibling_width {cap d : Nat} {xs top levels}
    (h : History parentHash d xs top levels) (start : Frontier d xs)
    (sizes : SizedTrace cap (top,levels)) (q : Nat) (hq : q ∈ indices xs) :
    ∀ digest ∈ siblings levels q, digest.length = 32 := by
  intro digest hd
  obtain ⟨⟨nodes,i⟩,pos,rfl⟩ := List.mem_map.mp hd
  obtain ⟨_,bound,eq⟩ := List.mem_zipIdx pos
  simp only [Nat.zero_add,Nat.sub_zero] at bound eq
  rw [eq]
  obtain ⟨ordered,existsAt⟩ := covered h start q hq i bound
  exact (sizes.levels _ (List.getElem_mem bound)).2 _ (chosen ordered existsAt)

/-- Concrete shared rows and levels, including the zero-depth case.
    Even a table of missing siblings is stored only once per depth. -/
def Material (v : FlatProtocol.Level) (root : Bytes) (width : Nat) (qs : List Nat)
    (ps : List Path) : Prop :=
  ∃ rows levels, indices rows = positions qs ∧ (∀ a ∈ rows, a.2.length = 8*v.words) ∧
    History parentHash v.depth (rows.map (leafHash v.words width)) [(0,root)] levels ∧
    SizedTrace qs.length ([(0,root)],levels) ∧ ps = paths v.words width rows levels qs

theorem material_continue {A : Type} (v : FlatProtocol.Level) (root : Bytes)
    (width : Nat) (qs : List Nat) (nonempty : qs ≠ []) (inside : ∀ q ∈ qs, q < 2^v.depth)
    (f g : List Path → Program A)
    (same : ∀ ps, Material v root width qs ps → f ps = g ps) :
    (readPaths v root width qs >>= f) = (readPaths v root width qs >>= g) := by
  simp only [readPaths,bind_assoc,pure_bind]
  apply fetch_sizes
  intro rows keys size
  have start : Frontier v.depth (rows.map (leafHash v.words width)) := by
    apply selected _ nonempty inside
    simpa [indices,leafHash,Function.comp_def] using keys
  have full : Digests (rows.map (leafHash v.words width)) := by
    intro a ha
    obtain ⟨p,_,rfl⟩ := List.mem_map.mp ha
    simp [leafHash,FlatProtocol.Hash.hash,Blake3Chunk.write]
  have small : (rows.map (leafHash v.words width)).length ≤ qs.length := by
    have len := congrArg List.length keys
    rw [indices,List.length_map] at len
    rw [List.length_map,len]
    exact position_count _
  apply visit_sizes _ _ _ full small
  rintro ⟨top,levels⟩ h sized
  have eq := root_guard (history_top h start) root
  dsimp only at h eq ⊢
  by_cases ok : top == [(0,root)]
  · have one : top = [(0,root)] := by simpa using ok
    subst top
    rw [same _ ⟨rows,levels,keys,size,h,sized,rfl⟩]
  · have bad : (top.all (fun x => x.2 == root)) = false := by
      rw [eq]
      simpa using ok
    simp [guard,bad]

theorem material (v : FlatProtocol.Level) (root : Bytes) (width : Nat) (qs : List Nat)
    (nonempty : qs ≠ []) (inside : ∀ q ∈ qs, q < 2^v.depth)
    (t u : State) (ps : List Path)
    (result : execute (readPaths v root width qs) t =
      Aeneas.Std.Result.ok (some (ps,u))) :
    Material v root width qs ps := by
  classical
  let f : List Path → Program Unit := fun x =>
    if Material v root width qs x then pure () else failure
  let g : List Path → Program Unit := fun _ => pure ()
  have eq := material_continue v root width qs nonempty inside f g
    (fun x valid => by simp [f,g,valid])
  have run := congrArg (fun p => execute p t) eq
  change execute (_ >>= f) t = execute (_ >>= g) t at run
  rw [PhysicalTape.bind_run,PhysicalTape.bind_run,result,Aeneas.Std.bind_ok,
    Aeneas.Std.bind_ok] at run
  by_contra bad
  simp only [f,g,ite_eq_right bad,PhysicalTape.reject] at run
  change Aeneas.Std.Result.ok none = Aeneas.Std.Result.ok (some ((), u)) at run
  simp at run

/-- Logical element and vector lengths for one opening. This is separate
    from allocation success, the source implementation of the containers,
    and the number of other openings retained in the transcript. -/
structure Representable (v : FlatProtocol.Level) (root : Bytes) (width : Nat) (qs : List Nat)
    (ps : List Path) : Prop where
  valid : ValidPaths v root width qs ps
  source : Material v root width qs ps
  root_size : root.length = 32
  count : ps.length = v.count
  limit : ps.length ≤ 226
  elements : ∀ p ∈ ps, p.leafIndex < 2^64 ∧ p.leaf.length ≤ 64 ∧ p.siblings.length ≤ 25 ∧
    (∀ w ∈ p.leaf, w < 2^64) ∧ (∀ b ∈ p.siblings, b.length = 32)
  tables : ∃ rows saved, indices rows = positions qs ∧ rows.length ≤ 226 ∧
    (∀ a ∈ rows, a.2.length ≤ 512) ∧ saved.length ≤ 25 ∧
    (∀ table ∈ saved, table.length ≤ 452 ∧ Digests table) ∧
    ps = paths v.words width rows saved qs

theorem storage_bounds (v : FlatProtocol.Level) (root : Bytes) (width : Nat)
    (qs : List Nat) (ps : List Path)
    (count : qs.length = v.count) (nonempty : qs ≠ []) (inside : ∀ q ∈ qs, q < 2^v.depth)
    (cap : v.count ≤ 226) (depth : v.depth ≤ 25) (fits : v.words ≤ width) (full : width ≤ 64)
    (valid : ValidPaths v root width qs ps) (source : Material v root width qs ps) :
    Representable v root width qs ps := by
  have n := congrArg List.length valid.1
  rw [List.length_map,count] at n
  refine ⟨valid,source,?_,n,by omega,?_,?_⟩
  · obtain ⟨_,_,_,_,_,sizes,_⟩ := source
    exact sizes.final_digests (0,root) (List.mem_cons_self ..)
  · obtain ⟨rows,saved,keys,_,h,sized,rfl⟩ := source
    have keyEq : indices (rows.map (leafHash v.words width)) = positions qs := by
      simpa [indices,leafHash,Function.comp_def] using keys
    have start := selected keyEq nonempty inside
    intro p hp
    obtain ⟨index,leaf,len,_⟩ := valid.2 p hp
    refine ⟨index.trans_le (Nat.pow_le_pow_right (by decide) (by omega)),by omega,by omega,?_⟩
    obtain ⟨q,hq,rfl⟩ := List.mem_map.mp hp
    have mem : q ∈ indices (rows.map (leafHash v.words width)) := by
      rw [keyEq,mem_positions]
      exact hq
    exact ⟨leaf_bound v.words width (pick rows q),sibling_width h start sized q mem⟩
  · obtain ⟨rows,saved,keys,size,h,sized,eq⟩ := source
    refine ⟨rows,saved,keys,?_,?_,(history_length h).le.trans depth,?_,eq⟩
    · have len := congrArg List.length keys
      rw [indices,List.length_map] at len
      have bound := position_count qs
      omega
    · intro a ha
      rw [size a ha]
      omega
    · intro t ht
      obtain ⟨le,ok⟩ := sized.levels t ht
      exact ⟨by omega,ok⟩

theorem word_cap (g : Shape) (width : g.lanes ≤ 64) (v : FlatProtocol.Level)
    (member : v ∈ levels g) : v.words ≤ 64 := by
  obtain ⟨⟨_,i⟩,_,rfl⟩ := List.mem_map.mp member
  by_cases h : i = 0 <;> simp [h,width]

/-- No assumptions about row contents, word ranges, sibling widths or
    a supplied path history. The successful read supplies them all. -/
theorem representable (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024)
    (v : FlatProtocol.Level) (member : v ∈ levels (shape k))
    (root : Bytes) (wide : Bool) (width : Nat) (padding : width = if wide then 64 else v.words)
    (qs : List Nat) (count : qs.length = v.count) (inside : ∀ q ∈ qs, q < 2^v.depth)
    (t u : State) (ps : List Path)
    (result : execute (readPaths v root width qs) t =
      Aeneas.Std.Result.ok (some (ps,u))) :
    Representable v root width qs ps := by
  obtain ⟨⟨_,small⟩,⟨_,lanes⟩⟩ := ReaderLevel.signer_bounds k lo hi
  obtain ⟨_,depth,pos,cap⟩ := PositionRoute.level_bounds _ small v member
  have nonempty : qs ≠ [] := by
    intro e
    simp [e] at count
    omega
  have words := word_cap _ lanes v member
  have bounds : v.words ≤ width ∧ width ≤ 64 := by rw [padding]; split <;> omega
  exact storage_bounds _ _ _ _ _ count nonempty inside cap depth bounds.1 bounds.2
    (observed v root wide width qs padding bounds.1 nonempty inside t u ps result)
    (material v root width qs nonempty inside t u ps result)

/-- A continuation after a whole sampled opening needs to compare the
    returned paths only in their actual range. All query preconditions
    above follow from the programmed sampler. -/
theorem sampled_paths {A : Type} (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024)
    (v : FlatProtocol.Level) (member : v ∈ levels (shape k))
    (root : Bytes) (wide : Bool) (width : Nat) (padding : width = if wide then 64 else v.words)
    (delay : Program Unit) (f g : List Nat → List Path → Program A)
    (same : ∀ qs ps, Representable v root width qs ps → f qs ps = g qs ps) :
    (do let qs ← PositionRoute.query v
        delay
        let ps ← readPaths v root width qs
        f qs ps) = (do
      let qs ← PositionRoute.query v
      delay
      let ps ← readPaths v root width qs
      g qs ps) := by
  classical
  obtain ⟨⟨_,small⟩,⟨_,lanes⟩⟩ := ReaderLevel.signer_bounds k lo hi
  obtain ⟨pos,depth,positive,cap⟩ := PositionRoute.level_bounds _ small v member
  have words := word_cap _ lanes v member
  have bounds : v.words ≤ width ∧ width ≤ 64 := by rw [padding]; split <;> omega
  apply sampled v ⟨pos,by omega⟩ positive
  intro qs count nonempty inside
  apply congrArg (Bind.bind delay)
  funext _
  let mid := fun ps => if ValidPaths v root width qs ps then f qs ps else g qs ps
  trans (readPaths v root width qs >>= mid)
  · apply read_continue v root wide width qs padding bounds.1 nonempty inside
    intro ps valid
    simp [mid,valid]
  · apply material_continue v root width qs nonempty inside
    intro ps source
    unfold mid
    split
    · rename_i valid
      exact same _ _ (storage_bounds _ _ _ _ _ count nonempty inside cap depth bounds.1
        bounds.2 valid source)
    · rfl

end Compact.Portable.MerkleFrontier
