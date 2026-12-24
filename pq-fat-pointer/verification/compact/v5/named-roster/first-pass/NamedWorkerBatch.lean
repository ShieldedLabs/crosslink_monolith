module
public import NamedWorkerBridge
public import Legacy.Lookup.Batch

@[expose] public section
namespace NamedRoster.Signer
open Aeneas Aeneas.Std
open FlatSpec HistoricalProtocol.Algebra
open RustSignature RustEval RustEval.Lookup FatPointer.Wiring
set_option maxHeartbeats 1200000
set_option maxRecDepth 2048

set_option linter.auxLemma false in
private theorem same_rule.{u} :
    @RustEval.Lookup.rule.match_1.{u} = @Prefix.evaluate.match_1.{u} := rfl

theorem fold_matches (plans : List Plan) (selector cols p : Point) :
    Prefix.evaluate plans selector cols p =
      foldPlans (eqTable selector) cols (eqTable p) plans.zipIdx := by
  unfold foldPlans Prefix.evaluate
  unfold chunk rule
  rw [same_rule]

/-- Mathematical guard failures and the complete batch of evaluated link
    equations agree once the piece plans have been tied to the signer order. -/
theorem batch_corresponds (plans : List Plan) (pieces : List Piece)
    (p q : List ScalarBridge.E) (cols : Col → ScalarBridge.E)
    (ordered : plans.zipIdx = pieces.map plan)
    (capacity : ∀ piece ∈ pieces, fits p q piece) :
    ∃ evaluations,
      List.Forall₂ (fun piece value => execute p q piece = .ok value) pieces evaluations ∧
      Prefix.evaluate plans (p.map ScalarBridge.scalar) (columns cols) (q.map ScalarBridge.scalar) =
        (merge cols evaluations).map encode := by
  obtain ⟨ts,each,combined⟩ := RustEval.Lookup.pieces p q cols pieces capacity (Vector.replicate 18 0,0)
  refine ⟨ts,each,?_⟩
  rw [fold_matches,ordered,foldPlans]
  unfold stepPlans at combined
  rw [combined]
  cases merge cols ts <;> simp [applyAmount,encode,Vector.get_eq_getElem]


noncomputable section

def initial (ctx : RustInstance.Instance) (path : RustPaths.Path) (r e : Grid) : State :=
  ⟨RustEval.initial r e (diag r e) (DigestWindow.key (erased path)),ctx.key,0#usize⟩

theorem initial_recorded (ctx : RustInstance.Instance) (path : RustPaths.Path) (r e : Grid) :
    RustEval.Recorded (RustEval.get r) (RustEval.get e) [] (initial ctx path r e).sink :=
  RustEval.init_ok _ _ _ _ (fun i => read_make _ i)

def scheduled (id : Bytes) (p : RustPaths.Path × Nat) : Option (Plan × Nat) :=
  (Prefix.fromPath id (Compact.Portable.PathVector.project p.1)).map (fun plan => (plan,p.2))

theorem one_piece {ctx : RustInstance.Instance} {st rowsBytes hints : Bytes}
    (formed : Instance.Matches ctx st rowsBytes hints) (path : RustPaths.Path) (selected : path ∈ ctx.paths.val)
    (p q : List ScalarBridge.E) (rank : Nat) :
    ∃ piece : Piece, ∃ out : State,
      scheduled (Prefix.packWords (Solver.input ctx).key) (path,rank) = some (plan piece) ∧
      piece.index = rank ∧
      namedRoot eval (initial ctx path (rows p rank) (rows q rank)) (workerPath path) = .ok out ∧
      execute p q piece = .ok out.sink := by
  obtain ⟨out,commands,success,count,wiring,_,refPlan⟩ :=
    constructed_schedule formed path selected (initial ctx path (rows p rank) (rows q rank))
      rfl rfl (initial_recorded ctx path (rows p rank) (rows q rank))
  let piece : Piece := ⟨rank,DigestWindow.key (erased path),commands⟩
  refine ⟨piece,out,?_,rfl,success,wiring⟩
  rw [scheduled,refPlan]
  change some (RustCall.planned out.next (commands.foldl RustEval.emit []),rank) = some (plan piece)
  simp only [RustCall.planned,plan,piece,count]

def corresponds (ctx : RustInstance.Instance) (p q : List ScalarBridge.E)
    (job : RustPaths.Path × Nat) (piece : Piece) : Prop :=
  ∃ out : State, piece.index = job.2 ∧
    namedRoot eval (initial ctx job.1 (rows p job.2) (rows q job.2)) (workerPath job.1) = .ok out ∧
    execute p q piece = .ok out.sink

theorem collect_pieces {ctx : RustInstance.Instance} {st rowsBytes hints : Bytes}
    (formed : Instance.Matches ctx st rowsBytes hints) (p q : List ScalarBridge.E)
    (jobs : List (RustPaths.Path × Nat)) (selected : ∀ job ∈ jobs, job.1 ∈ ctx.paths.val) :
    ∃ pieces,
      jobs.mapM (scheduled (Prefix.packWords (Solver.input ctx).key)) = some (pieces.map plan) ∧
      List.Forall₂ (corresponds ctx p q) jobs pieces := by
  induction jobs with
  | nil => exact ⟨[],rfl,.nil⟩
  | cons job jobs ih =>
    obtain ⟨piece,out,planEq,rank,success,computed⟩ :=
      one_piece formed job.1 (selected job (by simp)) p q job.2
    obtain ⟨rest,plans,paired⟩ := ih (fun x h => selected x (by simp [h]))
    refine ⟨piece :: rest,?_,.cons ⟨out,rank,success,computed⟩ paired⟩
    have first : scheduled (Prefix.packWords (Solver.input ctx).key) job = some (plan piece) := planEq
    simp [List.mapM_cons,first,plans]


theorem schedule_order (id : Bytes) (paths : List RustPaths.Path) (start : Nat) :
    (paths.zipIdx start).mapM (scheduled id) =
      (paths.mapM (fun path => Prefix.fromPath id (Compact.Portable.PathVector.project path))).map
        (fun plans => plans.zipIdx start) := by
  induction paths generalizing start with
  | nil => rfl
  | cons path rest ih =>
    rw [List.zipIdx_cons,List.mapM_cons,List.mapM_cons]
    simp only [scheduled,ih]
    cases Prefix.fromPath id (Compact.Portable.PathVector.project path) <;>
      cases rest.mapM (fun path => Prefix.fromPath id (Compact.Portable.PathVector.project path)) <;> rfl

theorem bounded_pieces (ctx : RustInstance.Instance) (p q : List ScalarBridge.E)
    (jobs : List (RustPaths.Path × Nat)) (pieces : List Piece)
    (same : List.Forall₂ (corresponds ctx p q) jobs pieces)
    (bounded : ∀ job ∈ jobs, 561*(job.2+1) ≤ 2^p.length ∧ 561*(job.2+1) ≤ 2^q.length) :
    ∀ piece ∈ pieces, fits p q piece := by
  induction same with
  | nil => simp
  | @cons job piece jobs pieces h tail ih =>
    intro cand mem
    rcases List.mem_cons.mp mem with rfl | mem
    · obtain ⟨_,rank,_,_⟩ := h
      unfold fits
      rw [rank]
      exact bounded job (by simp)
    · exact ih (fun x hx => bounded x (by simp [hx])) cand mem

theorem constructed_batch {ctx : RustInstance.Instance} {st rowsBytes hints : Bytes}
    (formed : Instance.Matches ctx st rowsBytes hints) (p q : List ScalarBridge.E)
    (cols : Col → ScalarBridge.E)
    (hp : 561*ctx.paths.val.length ≤ 2^p.length) (hq : 561*ctx.paths.val.length ≤ 2^q.length) :
    ∃ plans pieces evaluations,
      (Solver.input ctx).paths.mapM (Prefix.fromPath (Prefix.packWords (Solver.input ctx).key)) = some plans ∧
      List.Forall₂ (corresponds ctx p q) ctx.paths.val.zipIdx pieces ∧
      List.Forall₂ (fun piece value => execute p q piece = .ok value) pieces evaluations ∧
      Prefix.evaluate plans (p.map ScalarBridge.scalar) (columns cols) (q.map ScalarBridge.scalar) =
        (merge cols evaluations).map encode := by
  let id := Prefix.packWords (Solver.input ctx).key
  have selected : ∀ job ∈ ctx.paths.val.zipIdx, job.1 ∈ ctx.paths.val := by
    intro job h
    simpa using List.mem_map_of_mem (f := Prod.fst) h
  obtain ⟨pieces,plansEq,paired⟩ :=
    collect_pieces formed p q ctx.paths.val.zipIdx selected
  rw [schedule_order] at plansEq
  let plansInput := (ctx.paths.val.mapM (fun path => Prefix.fromPath id
    (Compact.Portable.PathVector.project path)))
  change plansInput.map (fun plans => plans.zipIdx 0) = some (pieces.map plan) at plansEq
  cases h : plansInput with
  | none => simp [h] at plansEq
  | some plans =>
    have order : plans.zipIdx = pieces.map plan := by simpa [h] using plansEq
    have len : ∀ job ∈ ctx.paths.val.zipIdx, 561*(job.2+1) ≤ 2^p.length ∧ 561*(job.2+1) ≤ 2^q.length := by
      intro job mem
      have pos := List.snd_lt_of_mem_zipIdx mem
      exact ⟨by omega,by omega⟩
    obtain ⟨evals,each,checked⟩ :=
      batch_corresponds plans pieces p q cols order (bounded_pieces ctx p q _ _ paired len)
    refine ⟨plans,pieces,evals,?_,paired,each,checked⟩
    unfold Solver.input Compact.Portable.PathVector.view
    rw [List.mapM_map]
    exact h

end
end NamedRoster.Signer
