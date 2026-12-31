module
import all Init.Control.State
import all Init.Control.Option
import all TapeSchedule
public import NativePhase
public import NativeSchedule

/-!
The translated native outer reader. Every indexed shape, including its
rounded width and final shift, comes from the production level schedule.
The only outstanding callback contract in the loop is NativePhase.OpenRows.
-/
@[expose] public section
namespace Compact.Portable.NativeOuter
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol ReaderNonce ReaderTranscript RustNonce NativeHandoff PhasePlan NativePhase
set_option maxHeartbeats 1350000
set_option maxRecDepth 2000

variable {E : Type}

def adapter (h : Hooks E) (bad : E) : RustOuter.Reader T E Root RustLevel.Schedule where
  schedule t mu lanes i length count := do
    let data ← RustLevel.schedule mu lanes i length count
    match data with
    | none => ok (.Err bad,t)
    | some d => ok (.Ok d,t)
  phase t root data count := RustPhase.run (reader h) t root data count

def total (vs : List FlatProtocol.Level) : Nat := (vs.map cost).sum

theorem budget (g : Shape) : total (levels g) = FrontReader.remaining g := by
  have eq : cost = TapeSchedule.bucket := by
    funext v
    unfold cost TapeSchedule.bucket
    split <;> omega
  have count := TapeSchedule.front_decomposition g
  unfold total FrontReader.remaining
  rw [eq, count]
  change _ = 56 + (FrontReader.prefixCost g + _) - _
  omega

private theorem reference (v : FlatProtocol.Level) (vs : List FlatProtocol.Level)
    (root : Bytes) (last : v.final = true → v.folds ≠ 6) :
    TapeSchedule.levelsWalk TapeOod.opening (v::vs) root =
      (step v root >>= fun next =>
        TapeSchedule.levelsWalk TapeOod.opening vs (next.getD root)) := by
  rw [TapeSchedule.levels_cons]
  cases e : v.final with
  | true =>
    have hf : (v.folds == 6) = false := by simp [last e]
    simp only [step,authenticate,prepare,e,hf,ite_true,bind_assoc,pure_bind,Option.getD]
  | false =>
    simp only [step,authenticate,prepare,e,Bool.false_eq_true,ite_false,TapeSchedule.post,
      bind_assoc,pure_bind,Option.getD]

def Authenticates (h : Hooks E) (tail : Bytes) (g : Shape) : Prop :=
  ∀ v ∈ levels g, OpenRows h tail v

private theorem dispatch (h : Hooks E) (bad : E) (mu lanes : Usize)
    (length count i : Usize) (xs : List (Nat × Nat)) (root : Root)
    (data : RustLevel.Schedule)
    (eq : RustLevel.schedule mu lanes i length count = ok (some data)) :
    OuterPlan.indexed (adapter h bad) mu lanes length.val ((count.val,i.val)::xs) root =
      chain (fun t => RustPhase.run (reader h) t root data count)
        (fun next => OuterPlan.indexed (adapter h bad) mu lanes length.val xs (next.getD root)) := by
  rw [OuterPlan.cons]
  funext t
  simp only [adapter,chain,eq,bind_ok,uncurry_apply_pair]

def views (g : Shape) (xs : List (Nat × Nat)) : List FlatProtocol.Level :=
  xs.map (fun a => (LevelPlan.expected g a).1)

theorem all_views (g : Shape) : views g (queries g.mu).zipIdx = levels g := rfl

/-- List induction is over the original indexed count slice, including
    repeated counts. The supplied length stays fixed for every lookup. -/
theorem indexed (h : Hooks E) (bad : E) (tail : Bytes) (g : Shape) (mu lanes : Usize)
    (hm : mu.val = g.mu) (hw : lanes.val = g.lanes)
    (range : 18 ≤ g.mu ∧ g.mu ≤ 30) (width : 1 ≤ g.lanes ∧ g.lanes ≤ 64)
    (rows : Authenticates h tail g) (xs : List (Nat × Nat))
    (valid : ∀ x ∈ xs, x ∈ (queries g.mu).zipIdx) (root : Root) :
    Check tail (total (views g xs)) (fun _ => ())
      (OuterPlan.indexed (adapter h bad) mu lanes (queries g.mu).length xs root)
      (TapeSchedule.levelsWalk TapeOod.opening (views g xs) (digest root)) := by
  induction xs generalizing root with
  | nil =>
    simpa only [total,views,List.map_nil,List.sum_nil,OuterPlan.indexed,
      TapeSchedule.levelsWalk,List.forIn_nil,pure_bind] using
      (pure_step (E := E) tail (fun _ => ()) root)
  | cons x xs ih =>
    have hq := List.mem_zipIdx_iff_getElem?.mp (valid x (by simp))
    obtain ⟨len,counts⟩ := ReaderLevel.query_bounds _ range
    have size := counts x.1 (List.mem_of_getElem? hq)
    have hi := (List.getElem?_eq_some_iff.mp hq).1
    have cap : 226 ≤ Usize.max := by scalar_tac
    let length := machine (queries g.mu).length (by unfold fitsWord; omega)
    let n := machine x.1 (by unfold fitsWord; omega)
    let i := machine x.2 (by unfold fitsWord; omega)
    obtain ⟨out,eq,v,s,atLevel,okrow,agree⟩ :=
      found (PhasePlan.indexed mu lanes i length n g hm hw range width rfl hq)
    subst out
    have member := List.mem_of_getElem? atLevel
    have final : v.final = true → v.folds ≠ 6 := fun a => (agree.2.2.2.2.2.2.2 a).1
    have here : views g (x::xs) = v :: views g xs := by
      simp only [levels,List.getElem?_map,List.getElem?_zipIdx,machine_val,i,hq,
        Option.map_some,Nat.zero_add,Option.some.injEq] at atLevel
      subst v
      rfl
    have cost_cons : total (v :: views g xs) = cost v + total (views g xs) := by
      simp [total]
    rw [here,cost_cons,reference v _ _ final]
    change Check _ _ _ (OuterPlan.indexed _ _ _ length.val ((n.val,i.val)::xs) _) _
    rw [dispatch h bad mu lanes length n i xs root s eq]
    apply (NativePhase.run h g range.2 v member tail (rows v member) root s n agree).seq
    intro next
    have rest := ih (fun a ha => valid a (List.mem_cons_of_mem _ ha)) (next.getD root)
    cases next <;> exact rest

theorem run (h : Hooks E) (bad : E) (tail : Bytes) (g : Shape)
    (mu lanes : Usize) (hm : mu.val = g.mu) (hw : lanes.val = g.lanes)
    (range : 18 ≤ g.mu ∧ g.mu ≤ 30) (width : 1 ≤ g.lanes ∧ g.lanes ≤ 64)
    (rows : Authenticates h tail g) (counts : Slice Usize)
    (same : OuterPlan.numbers counts = queries g.mu) (root : Root) :
    Check tail (FrontReader.remaining g) (fun _ => ())
      (fun t => RustOuter.run (adapter h bad) t root mu lanes counts)
      (TapeSchedule.levelsWalk TapeOod.opening (levels g) (digest root)) := by
  have steps := indexed h bad tail g mu lanes hm hw range width rows
    (queries g.mu).zipIdx (fun _ a => a) root
  rw [all_views,budget] at steps
  simp only [OuterPlan.run_eq,same]
  exact steps

/-- The actual translated rate-one query counts and phase loop on every
    supported number of signers. No external count table premise. -/
theorem signers (h : Hooks E) (bad : E) (tail : Bytes) (k : Nat)
    (lo : 1 ≤ k) (hi : k ≤ 1024) (mu lanes : Usize)
    (hm : mu.val = (shape k).mu) (hw : lanes.val = (shape k).lanes)
    (rows : Authenticates h tail (shape k)) :
    ∃ counts, RustWhirConfig.whir.whir_queries mu 1#usize = ok (some counts) ∧
      ∀ root, Check tail (FrontReader.remaining (shape k)) (fun _ => ())
        (fun t => RustOuter.run (adapter h bad) t root mu lanes counts)
        (TapeSchedule.levelsWalk TapeOod.opening (levels (shape k)) (digest root)) := by
  obtain ⟨range,width⟩ := ReaderLevel.signer_bounds k lo hi
  obtain ⟨counts,lookup,same⟩ := NativeSchedule.lookup_exact (shape k) range
  have fits : fitsWord (shape k).mu := range.2.trans (by scalar_tac)
  rw [NativeSchedule.lookup,dite_eq_left fits,
    show machine (shape k).mu fits = mu from UScalar.eq_of_val_eq hm.symm] at lookup
  exact ⟨counts,lookup,run h bad tail _ mu lanes hm hw range width rows counts same⟩

end Compact.Portable.NativeOuter
