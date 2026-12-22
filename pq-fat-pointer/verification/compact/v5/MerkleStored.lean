module
import all Init.Control.State
import all Init.Control.Option
import all PhysicalTape
import all TapeBufferReader
public import MerkleVisit

/-! The checked opening returns actual per-occurrence paths. Recover the
    precise event consumed by the independent arithmetic verifier from
    those paths alone, including every repeated occurrence. -/
@[expose] public section
namespace Compact.Portable.MerkleFrontier
open FlatSpec PhysicalTape

set_option maxHeartbeats 1500000

theorem back_size {A : Type} (n : Nat) (f g : Bytes → Program A)
    (same : ∀ row, row.length = n → f row = g row) :
    (PhysicalChecks.back (PhysicalChecks.row n) >>= f) =
      (PhysicalChecks.back (PhysicalChecks.row n) >>= g) := by
  funext t
  change execute (_ >>= f) t = execute (_ >>= g) t
  obtain ⟨raw,h,eq⟩ := TapeBufferReader.found (PhysicalChecks.row_law n t.back)
  rw [PhysicalTape.bind_run,PhysicalTape.bind_run,PhysicalChecks.back,exec_primitive,
    h,Aeneas.Std.bind_ok]
  rcases raw with _ | ⟨v,rem⟩
  · simp only [Option.map_none,Aeneas.Std.bind_ok]
  unfold TapeCursor.cutBack at eq
  split at eq
  · rename_i enough
    simp only [Option.map_some,Option.some.injEq,Prod.mk.injEq] at eq
    have len : v.length = n := by rw [eq.1,List.length_drop]; omega
    simp only [Option.map_some,Aeneas.Std.bind_ok,same v len]
  · contradiction

theorem fetch_sizes {A : Type} (n : Nat) (keys : List Nat) (f g : List Node → Program A)
    (same : ∀ rows, indices rows = keys → (∀ a ∈ rows, a.2.length = n) → f rows = g rows) :
    (fetch (PhysicalChecks.back (PhysicalChecks.row n)) keys >>= f) =
      (fetch (PhysicalChecks.back (PhysicalChecks.row n)) keys >>= g) := by
  induction keys generalizing f g with
  | nil => simpa [fetch] using same [] rfl (by simp)
  | cons q qs ih =>
    unfold fetch at *
    simp only [List.mapM_cons, bind_assoc, pure_bind]
    apply back_size
    intro value len
    apply ih
    intro rows eq size
    apply same
    · simp [indices] at eq ⊢
      exact eq
    · simp only [List.forall_mem_cons]
      exact ⟨len,size⟩

def answer (words width : Nat) (p : Path) : Bytes :=
  encodeWords (p.leaf.drop (width - words))

theorem recovered (words width : Nat) (rows : List Node) (levels : List (List Node))
    (qs : List Nat) (keys : indices rows = positions qs)
    (size : ∀ a ∈ rows, a.2.length = 8*words) :
    (paths words width rows levels qs).map (answer words width) = qs.map (pick rows) := by
  rw [paths,List.map_map]
  apply List.map_congr_left
  intro i hi
  have sorted : Sorted rows := (sorted_iff _).mpr (keys.symm ▸ positions_strict qs)
  have mem : i ∈ indices rows := by rw [keys, mem_positions]; exact hi
  have keep : (List.replicate (width-words) 0 ++ unpack words (pick rows i)).drop
      (width-words) = unpack words (pick rows i) := by simp
  exact (congrArg encodeWords keep).trans (unpack_exact words _ (size _ (chosen sorted mem)))

def leafHash (words width : Nat) (row : Node) : Node :=
  (row.1,FlatProtocol.Hash.hash "WHIR/leaf" (encodeWords (leafWords words width row.2)))

theorem leafHashes (wide : Bool) (words width : Nat) (rows : List Node)
    (padding : width = if wide then 64 else words) (fits : words ≤ width)
    (size : ∀ a ∈ rows, a.2.length = 8*words) :
    rows.map (leafHash words width) = rows.map (image wide words) := by
  apply List.map_congr_left
  intro row h
  rw [leafHash,image,(padded_exact _ _ _ _ (size row h) padding fits).2]

def readPaths (v : FlatProtocol.Level) (root : Bytes)
    (width : Nat) (qs : List Nat) : Program (List Path) := do
  let rows ← fetch (PhysicalChecks.back (PhysicalChecks.row (8*v.words))) (positions qs)
  let (top,levels) ← traverse v.depth (rows.map (leafHash v.words width))
  guard (top.all (fun x => x.2 == root))
  pure (paths v.words width rows levels qs)

def event (v : FlatProtocol.Level) (width : Nat) (ps : List Path) : FlatProtocol.Event :=
  .opening v (ps.map Path.leafIndex) (ps.map (answer v.words width))

def logged (v : FlatProtocol.Level) (root : Bytes)
    (width : Nat) (qs : List Nat) : Program Unit := do
  let ps ← readPaths v root width qs
  PhysicalChecks.record (event v width ps)

theorem logged_eq (v : FlatProtocol.Level) (root : Bytes) (wide : Bool)
    (width : Nat) (qs : List Nat)
    (padding : width = if wide then 64 else v.words) (fits : v.words ≤ width) :
    logged v root width qs = opening v root wide qs := by
  simp only [logged,readPaths,opening,bind_assoc,pure_bind]
  apply fetch_sizes
  intro rows keys size
  rw [leafHashes wide _ _ rows padding fits size,← projection]
  simp only [bind_assoc,pure_bind,event,order,recovered _ _ _ _ _ keys size]

theorem logged_exact (v : FlatProtocol.Level) (root : Bytes) (wide : Bool) (width : Nat)
    (qs : List Nat) (padding : width = if wide then 64 else v.words) (fits : v.words ≤ width)
    (nonempty : qs ≠ []) (inside : ∀ q ∈ qs, q < 2^v.depth) :
    Sim (logged v root width qs) (FlatProtocol.openRows v root wide qs) := by
  rw [logged_eq v root wide width qs padding fits]
  exact opening_exact v root wide qs nonempty inside

def ValidPaths (v : FlatProtocol.Level) (root : Bytes) (width : Nat)
    (qs : List Nat) (ps : List Path) : Prop :=
  ps.map Path.leafIndex = qs ∧ ∀ p ∈ ps,
    p.leafIndex < 2^v.depth ∧ p.leaf.length = width ∧ p.siblings.length = v.depth ∧
    p.leaf.take (width-v.words) = List.replicate (width-v.words) 0 ∧
    climb parentHash p.leafIndex (FlatProtocol.Hash.hash "WHIR/leaf" (encodeWords p.leaf))
      p.siblings = root

theorem read_continue {A : Type} (v : FlatProtocol.Level) (root : Bytes) (wide : Bool)
    (width : Nat) (qs : List Nat)
    (padding : width = if wide then 64 else v.words) (fits : v.words ≤ width)
    (nonempty : qs ≠ []) (inside : ∀ q ∈ qs, q < 2^v.depth)
    (f g : List Path → Program A)
    (same : ∀ ps, ValidPaths v root width qs ps → f ps = g ps) :
    (readPaths v root width qs >>= f) = (readPaths v root width qs >>= g) := by
  simp only [readPaths,bind_assoc,pure_bind]
  apply fetch_sizes
  intro rows keys size
  rw [leafHashes wide _ _ rows padding fits size]
  have start : Frontier v.depth (rows.map (image wide v.words)) := by
    apply selected _ nonempty inside
    simpa [indices,image,Function.comp_def] using keys
  refine accepted_continue root _ _ start (fun levels => f (paths v.words width rows levels qs))
    (fun levels => g (paths v.words width rows levels qs)) ?_
  intro levels h
  apply same
  refine ⟨order ..,?_⟩
  intro p hp
  obtain ⟨index,leaf,depth,path⟩ :=
    authentic _ _ _ _ _ _ _ _ padding fits size keys nonempty inside h p hp
  refine ⟨index,leaf,depth,?_,path⟩
  obtain ⟨q,_,rfl⟩ := List.mem_map.mp hp
  simp [leafWords]

/-- This is conditional solely on the checked reader succeeding, together
    with the public level and position bounds. No unseen history is assumed. -/
theorem observed (v : FlatProtocol.Level) (root : Bytes) (wide : Bool)
    (width : Nat) (qs : List Nat)
    (padding : width = if wide then 64 else v.words) (fits : v.words ≤ width)
    (nonempty : qs ≠ []) (inside : ∀ q ∈ qs, q < 2^v.depth)
    (t u : State) (ps : List Path)
    (result : execute (readPaths v root width qs) t =
      Aeneas.Std.Result.ok (some (ps,u))) :
    ValidPaths v root width qs ps := by
  classical
  let f : List Path → Program Unit := fun x =>
    if ValidPaths v root width qs x then pure () else failure
  let g : List Path → Program Unit := fun _ => pure ()
  have eq := read_continue v root wide width qs padding fits nonempty inside f g
    (fun x valid => by simp [f,g,valid])
  have run := congrArg (fun p => execute p t) eq
  change execute (_ >>= f) t = execute (_ >>= g) t at run
  rw [PhysicalTape.bind_run,PhysicalTape.bind_run,result,Aeneas.Std.bind_ok,
    Aeneas.Std.bind_ok] at run
  by_contra bad
  simp only [f,g,ite_eq_right bad,PhysicalTape.reject] at run
  change Aeneas.Std.Result.ok none = Aeneas.Std.Result.ok (some ((), u)) at run
  simp at run

end Compact.Portable.MerkleFrontier
