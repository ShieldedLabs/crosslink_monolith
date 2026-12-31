module
public import NamedWorkerBatch
public import Legacy.NativeWire.Output

@[expose] public section
namespace NamedRoster.Signer
open Aeneas Aeneas.Std Result
open FlatSpec HistoricalProtocol.Algebra ScalarBridge
open RustSignature RustEval RustEval.Lookup RustEval.Window FatPointer.Wiring
open scoped FlatTranspose
set_option maxHeartbeats 1400000
set_option maxRecDepth 2048

noncomputable section

/-- The checked leaf-worker operations around the extracted named builder. -/
def work (m : Machine) (ctx : RustInstance.Instance) (random eq : NativeWire.Prepared)
    (cols : Col → E) (job : RustPaths.Path × Nat) : Result (Option (E × List E)) := do
  let r ← NativeWire.read m.toBackend random (561*job.2) 561
  let e ← NativeWire.read m.toBackend eq (561*job.2) 561
  let d ← chunks m.toBackend (fun i => r[i]?.getD zero) (fun i => e[i]?.getD zero) 0 561
  let b ← namedRoot eval
    ⟨RustEval.initial (toGrid r) (toGrid e) (toGrid d) (DigestWindow.key (erased job.1)),ctx.key,0#usize⟩
    (workerPath job.1)
  inspect m b.sink cols

theorem work_exact (m : Machine) (ctx : RustInstance.Instance) (p q : List E) (cols : Col → E)
    (job : RustPaths.Path × Nat) (piece : Piece) (t : Evaluation)
    (corr : corresponds ctx p q job piece) (row : execute p q piece = ok t)
    (minP : 10 ≤ p.length) (minQ : 10 ≤ q.length)
    (fitP : 561*(job.2+1) ≤ 2^p.length) (fitQ : 561*(job.2+1) ≤ 2^q.length) :
    work m ctx (NativeWire.expected p) (NativeWire.expected q) cols job =
      ok ((checked t cols).map toList) := by
  obtain ⟨out,_,made,computed⟩ := corr
  rw [work,NativeWire.read_ok,NativeWire.read_ok,
    window_ok _ _ _ _ minP (by omega),bind_ok,window_ok _ _ _ _ minQ (by omega),bind_ok,
    chunks_eq,bind_ok,grid_eq,grid_eq,grid_diag]
  change (do
    let b ← namedRoot eval (initial ctx job.1 (rows p job.2) (rows q job.2)) (workerPath job.1)
    inspect m b.sink cols) = _
  rw [made]
  simp only [bind_tc_eq,bind_ok,inspect_ok]
  rw [computed] at row
  rw [Result.ok_injective row]

def gather (run : RustPaths.Path × Nat → Result (Option (E × List E))) :
    List (RustPaths.Path × Nat) → Result (Option Amount)
  | [] => ok (some 0)
  | job :: rest => do
    let out ← run job
    match out with
    | none => ok none
    | some a =>
      let more ← gather run rest
      ok (combine (some (LinkRun.recover a)) more)

theorem gather_exact (m : Machine) (ctx : RustInstance.Instance) (p q : List E) (cols : Col → E)
    (jobs : List (RustPaths.Path × Nat)) (pieces : List Piece) (ts : List Evaluation)
    (workPairs : List.Forall₂ (corresponds ctx p q) jobs pieces)
    (outPairs : List.Forall₂ (fun piece t => execute p q piece = ok t) pieces ts)
    (minP : 10 ≤ p.length) (minQ : 10 ≤ q.length)
    (bounds : ∀ job ∈ jobs, 561*(job.2+1) ≤ 2^p.length ∧ 561*(job.2+1) ≤ 2^q.length) :
    gather (work m ctx (NativeWire.expected p) (NativeWire.expected q) cols) jobs = ok (merge cols ts) := by
  induction workPairs generalizing ts with
  | nil => cases outPairs; rfl
  | @cons job piece jobs pieces same rest ih =>
    cases outPairs with
    | @cons _ t _ ts value more =>
      have fit := bounds job (by simp)
      have eq := work_exact m ctx p q cols job piece t same value minP minQ fit.1 fit.2
      specialize ih ts more (fun j hj => bounds j (by simp [hj]))
      rw [gather,eq,bind_ok]
      rw [show merge cols (t::ts) = combine (checked t cols) (merge cols ts) by simp [merge]]
      cases v : checked t cols with
      | none => rfl
      | some value =>
        simp only [Option.map_some,ih,bind_ok,LinkRun.recover_list]

def evaluateNative (m : Machine) (ctx : RustInstance.Instance)
    (selector cols reversed : NativeWire.Point) : Result NativeWire.Reply := do
  let random ← NativeWire.prepare selector
  let eq ← NativeWire.prepare reversed
  let total ← gather (work m ctx random eq (LinkRun.asColumns (NativeWire.point cols))) ctx.paths.val.zipIdx
  ok (NativeWire.reply total)

theorem coefficient_eval {ctx : RustInstance.Instance} {st rowsBytes hints : Bytes}
    (formed : Instance.Matches ctx st rowsBytes hints) (m : Machine)
    (selector cols reversed : NativeWire.Point)
    (wideP : selector.val.length ≤ 20) (wideQ : reversed.val.length ≤ 20)
    (minP : 10 ≤ selector.val.length) (minQ : 10 ≤ reversed.val.length)
    (fitP : 561*ctx.paths.val.length ≤ 2^selector.val.length)
    (fitQ : 561*ctx.paths.val.length ≤ 2^reversed.val.length) :
    ∃ plans out,
      (Solver.input ctx).paths.mapM (Prefix.fromPath (Prefix.packWords (Solver.input ctx).key)) = some plans ∧
      evaluateNative m ctx selector cols reversed = ok out ∧
      NativeWire.decode out =
        Prefix.evaluate plans ((NativeWire.elems selector).map scalar)
          (columns (LinkRun.asColumns (NativeWire.point cols))) ((NativeWire.elems reversed).map scalar) := by
  let p := NativeWire.elems selector
  let q := NativeWire.elems reversed
  let c := LinkRun.asColumns (NativeWire.point cols)
  have sizeP : p.length = selector.val.length := by simp [p,NativeWire.elems,NativeWire.point]
  have sizeQ : q.length = reversed.val.length := by simp [q,NativeWire.elems,NativeWire.point]
  obtain ⟨plans,pieces,values,planned,pairs,computed,eq⟩ :=
    constructed_batch formed p q c (by rwa [sizeP]) (by rwa [sizeQ])
  have h : ∀ job ∈ ctx.paths.val.zipIdx, 561*(job.2+1) ≤ 2^p.length ∧ 561*(job.2+1) ≤ 2^q.length := by
    intro job mem
    have pos := List.snd_lt_of_mem_zipIdx mem
    rw [sizeP,sizeQ]
    omega
  have sum := gather_exact m ctx p q c _ pieces values pairs computed
    (by rwa [sizeP]) (by rwa [sizeQ]) h
  refine ⟨plans,NativeWire.reply (merge c values),planned,?_,?_⟩
  · rw [evaluateNative,NativeWire.prepare_ok _ wideP,bind_ok,
      NativeWire.prepare_ok _ wideQ,bind_ok,sum,bind_ok]
  · exact (NativeWire.decode_reply _).trans eq.symm


theorem link_dimensions (n : Nat) (nMax : n ≤ 1024) :
    let width := (HistoricalProtocol.shape n).logCalls
    10 ≤ width ∧ width ≤ 20 ∧ 561*n ≤ 2^width := by
  change 10 ≤ max 10 ((561*n-1).log2+1) ∧
      max 10 ((561*n-1).log2+1) ≤ 20 ∧ 561*n ≤ 2^(max 10 ((561*n-1).log2+1))
  have space : 561*n-1 < 2^((561*n-1).log2+1) := Nat.lt_log2_self
  refine ⟨le_max_left ..,?_,Nat.le_trans (by omega) (Nat.pow_le_pow_right (by decide) (le_max_right ..))⟩
  have bound : (561*n-1).log2 < 20 := by
    by_contra! bad
    have nonzero : 561*n-1 ≠ 0 := by
      intro h
      rw [h] at bad
      contradiction
    have tooLarge := (Nat.le_log2 (k:=20) nonzero).mp bad
    omega
  omega

theorem checked_coefficients {ctx : RustInstance.Instance} {st rowsBytes hints : Bytes}
    (formed : Instance.Matches ctx st rowsBytes hints) (m : Machine)
    (selector cols reversed : NativeWire.Point)
    (nMax : ctx.paths.val.length ≤ 1024)
    (selectorSize : selector.val.length = (HistoricalProtocol.shape ctx.paths.val.length).logCalls)
    (reverseSize : reversed.val.length = (HistoricalProtocol.shape ctx.paths.val.length).logCalls)
    (colSize : cols.val.length = 18) :
    ∃ plans out,
      (Solver.input ctx).paths.mapM (Prefix.fromPath (Prefix.packWords (Solver.input ctx).key)) = some plans ∧
      evaluateNative m ctx selector cols reversed = ok out ∧
      NativeWire.decode out =
        Prefix.evaluate plans (NativeWire.point selector) (NativeWire.point cols) (NativeWire.point reversed) := by
  obtain ⟨small,big,fits⟩ := link_dimensions ctx.paths.val.length nMax
  obtain ⟨plans,out,ordered,replied,agreement⟩ := coefficient_eval formed m selector cols reversed
    (selectorSize.symm ▸ big) (reverseSize.symm ▸ big) (selectorSize.symm ▸ small) (reverseSize.symm ▸ small)
    (selectorSize.symm ▸ fits) (reverseSize.symm ▸ fits)
  refine ⟨plans,out,ordered,replied,?_⟩
  rw [agreement,NativeWire.elems,NativeWire.elems,fold_matches,fold_matches,LinkRun.columns_norm _ (by
    simpa [NativeWire.point] using colSize),List.map_map,List.map_map]
  have canon : scalar ∘ ofScalar = LinkRun.canon := rfl
  rw [canon,LinkRun.table_norm,LinkRun.table_norm]
  simp only [foldPlans,LinkRun.chunk_norm]

end
end NamedRoster.Signer
