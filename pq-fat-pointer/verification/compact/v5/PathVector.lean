module
public import PathContext

/-! Direct Aeneas translation of the production Vec<Path> sink.
    At most 1,024 appends can be made to the initially empty vector. -/
@[expose] public section
namespace Compact.Portable.PathVector
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatProtocol PathWords PathCount PathReader

set_option maxHeartbeats 1200000

abbrev Paths := alloc.vec.Vec RustPaths.Path
abbrev sink := RustPaths.alloc.vec.VecPath.Insts.Rust_pathsSink

def project (p : RustPaths.Path) : PathReader.Path :=
  ⟨limbs p.pk, limbs p.digest, p.messages.val.map limbs⟩

def view (v : Paths) : List PathReader.Path := v.val.map project

private theorem limbs_injective {n : Usize} : Function.Injective (@limbs n) := by
  intro a b h
  rw [Array.eq_iff]
  exact List.map_injective_iff.mpr (fun _ _ h => UScalar.eq_of_val_eq h) h

/-- None of the six key words, four digest words or three ordered pairs
    of message words is lost in the comparison with the list model. -/
theorem project_injective : Function.Injective project := by
  rintro ⟨pk,digest,messages⟩ ⟨pk',digest',messages'⟩ h
  simp only [project, PathReader.Path.mk.injEq] at h
  rw [limbs_injective h.1, limbs_injective h.2.1,
    (Array.eq_iff _ _).mpr (List.map_injective_iff.mpr limbs_injective h.2.2)]

theorem view_injective : Function.Injective view := by
  intro a b h
  exact (alloc.vec.Vec.eq_iff _ _).mpr (List.map_injective_iff.mpr project_injective h)

theorem push (v : Paths) (key : Std.Array U64 6#usize) (digest : Std.Array U64 4#usize)
    (messages : Std.Array (Std.Array U64 2#usize) 3#usize)
    (room : v.val.length < 1024) :
    sink.push_path v key digest messages ⦃ w =>
      w.val = v.val ++ [⟨key, digest, messages⟩] ⦄ := by
  exact alloc.vec.Vec.push_spec v ⟨key, digest, messages⟩ (by scalar_tac)

theorem appends : AppendsBelow sink view 1024 := by
  intro v key digest messages room
  apply spec_mono (push v key digest messages (by simpa [view] using room))
  intro w hw
  simp [view, hw, project]

private theorem success (n : Usize) (b : Bitmap) (rows hints : Slice U8)
    (good : reject n.val rows.val.length hints.val.length
        (marked b 0 n.val).length = none) :
    RustPaths.read sink (alloc.vec.Vec.new RustPaths.Path) n b rows hints ⦃ result =>
      result.1 = .Ok () ∧ view result.2 =
        model (bytes rows) (bytes hints) (marked b 0 n.val) 0 ⦄ := by
  apply dispatch
  · intro e h
    rw [good] at h
    contradiction
  · intro h
    obtain ⟨_, bound, rsize, _, hsize⟩ := (PathReader.accepts ..).mp h
    have count := length_le b 0 n.val
    apply spec_mono (loop_bounded sink view 1024 appends (alloc.vec.Vec.new RustPaths.Path)
      n b rows hints 0#usize 0#usize bound (by scalar_tac) (by scalar_tac) rsize
      (by simp [view, alloc.vec.Vec.new]; omega) (by simpa using hsize))
    intro y hy
    exact ⟨rfl, by simpa [view, alloc.vec.Vec.new] using hy⟩

/-- Full typed vector or the exact native error, without any callback
    hypothesis. This includes every representable malformed slice. -/
theorem read (n : Usize) (b : Bitmap) (rows hints : Slice U8) :
    RustPaths.read_vec n b rows hints ⦃ result =>
      match reject n.val rows.val.length hints.val.length (marked b 0 n.val).length with
      | some e => result = .Err e
      | none => ∃ v, result = .Ok v ∧ v.val.length ≤ 1024 ∧
          view v = model (bytes rows) (bytes hints) (marked b 0 n.val) 0 ⦄ := by
  unfold RustPaths.read_vec
  cases h : reject n.val rows.val.length hints.val.length (marked b 0 n.val).length with
  | some e =>
    apply spec_bind (failure sink (alloc.vec.Vec.new RustPaths.Path) n b rows hints e h)
    rintro _ rfl
    simp [spec_ok]
  | none =>
    apply spec_bind (success n b rows hints h)
    rintro ⟨status,v⟩ ⟨eq, hv⟩
    change status = .Ok () at eq
    change view v = _ at hv
    have size := congrArg List.length hv
    simp [view, model] at size
    have count := length_le b 0 n.val
    have bound := ((PathReader.accepts ..).mp h).2.1
    subst status
    have small : v.val.length ≤ 1024 := by omega
    simp [spec_ok, small, hv]

/-- Pointwise agreement including error cause and all output fields. -/
theorem agreement (n : Usize) (b : Bitmap) (rows hints : Slice U8) :
    RustPaths.read_vec n b rows hints ⦃ r =>
      RustPaths.read adapter [] n b rows hints ⦃ a =>
        match r with
        | .Err e => a = (.Err e, [])
        | .Ok v => a = (.Ok (), view v) ⦄ ⦄ := by
  apply spec_mono (read n b rows hints)
  intro r hr
  apply spec_mono (PathReader.read [] n b rows hints)
  intro a ha
  split at hr
  · rename_i e he
    simp [hr, ha, he]
  · rename_i he
    obtain ⟨v,rfl,_,hv⟩ := hr
    simp [ha, he, hv]

private theorem found {α : Type} {x : Result α} {P : α → Prop}
    (h : spec x P) : ∃ a, x = ok a ∧ P a := by
  cases x using Result.cases with
  | ret a => exact ⟨a, rfl, (spec_ok _).mp h⟩
  | vis => simp at h
  | div => simp at h

/-- The actual vector returned for a decoded admitted input, before any
    projection at the outer call site. The vector view is injective. -/
theorem admitted (i : Input) (f : RustDecode.Fields)
    (matchFields : ReaderDecode.Matches f i.s) (n : Usize) (hn : n.val = f.seats.val) :
    RustPaths.read_vec n f.bitmap i.rows i.hints ⦃ result =>
      ∃ v, result = .Ok v ∧ v.val.length = i.s.signers.card ∧
        view v = expected i ∧ (view v).map recover = inputs i ⦄ := by
  apply spec_mono (agreement ..)
  intro r hr
  obtain ⟨a,ha,eq⟩ := found hr
  have h := PathReader.admitted adapter id PathReader.appends [] i f matchFields n hn
  rw [ha, spec_ok] at h
  cases r with
  | Err e => simp [eq] at h
  | Ok v =>
    simp [eq] at h
    refine ⟨v, rfl, ?_, h, ?_⟩
    · simpa [view] using (congrArg List.length h).trans (expected_count i)
    · rw [h, recover_expected]

/-- Follow the same translated public-statement decoder but select the
    actual Vec<Path> reader. Project only at the final return. -/
def readContext (st rows hints : Slice U8) : Result (Option (List PathReader.Path)) := do
  let parsed ← RustDecode.statement st
  match parsed with
  | none => ok none
  | some f => do
    let n ← lift (UScalar.cast .Usize f.seats)
    let result ← RustPaths.read_vec n f.bitmap rows hints
    match result with
    | .Err _ => ok none
    | .Ok v => ok (some (view v))

/-- Extensional agreement for all inputs including malformed statements. -/
theorem same (st rows hints : Slice U8) :
    readContext st rows hints = PathReader.readContext st rows hints := by
  unfold readContext PathReader.readContext
  congr 1
  funext parsed
  cases parsed with
  | none => rfl
  | some f =>
    dsimp only
    congr 1
    funext n
    obtain ⟨r,hr,p⟩ := found (agreement n f.bitmap rows hints)
    obtain ⟨a,ha,eq⟩ := found p
    rw [hr, ha]
    cases r <;> simp [eq]

theorem readContext_eq (i : Input) :
    readContext i.st i.rows i.hints ⦃ result => result = some (expected i) ⦄ := by
  rw [same]
  exact PathReader.readContext_eq i

theorem plans (i : Input) :
    readContext i.st i.rows i.hints ⦃ result =>
      ∃ paths, result = some paths ∧ paths.length = i.s.signers.card ∧
        paths.map recover = inputs i ∧
        paths.map (plan i.s.vote.identity.val ∘ recover) =
          (seats i.s).zipIdx.map fun (j,k) =>
            ((Algebra.signature i.s.vote.identity.val (i.r j).key.val
              (((bytes i.hints).drop (80*k)).take 80)).run {}).2 ⦄ := by
  rw [same]
  exact PathReader.plans i

end Compact.Portable.PathVector
