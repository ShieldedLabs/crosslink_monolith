module
public import NamedPrefix
public import Legacy.NamedWorkerReference

@[expose] public section
namespace NamedRoster.Signer
open Aeneas Aeneas.Std
open FlatSpec HistoricalProtocol.Algebra
open RustSignature
set_option maxHeartbeats 1200000

def erased (p : RustPaths.Path) : HistoricalPaths.Path :=
  ⟨p.pk,p.digest,p.messages⟩

/-- Keep the exact optional name supplied by the release path reader. -/
def workerPath (p : RustPaths.Path) : RustSignature.NamedPath :=
  namedProject (erased p) p.finalizer

theorem reference_plan (id : Bytes) (p : RustPaths.Path) (named : Std.Array U64 4#usize) :
    RustSignature.reference id (erased p) named =
    Prefix.signerPlan id
      (Prefix.packWords (Compact.Portable.PathWords.limbs p.pk))
      (Prefix.packWords (Compact.Portable.PathWords.limbs named))
      (Prefix.packWords (Compact.Portable.PathWords.limbs p.digest ++
        (p.messages.val.map Compact.Portable.PathWords.limbs).flatten)) := by
  have words {n : Usize} (a : Std.Array U64 n) :
      HistoricalCompact.Portable.PathWords.limbs a = Compact.Portable.PathWords.limbs a := rfl
  have pairLimbs :
      @HistoricalCompact.Portable.PathWords.limbs 2#usize =
      @Compact.Portable.PathWords.limbs 2#usize := funext words
  have pred : PlanFrame.nonFirst = (fun a : Assignment => a.call != 0) := rfl
  have header (id nameBytes : Bytes) :
      PlanFrame.firstNamed id nameBytes = (Prefix.messagePlan id nameBytes).rules := by
    unfold PlanFrame.firstNamed PlanFrame.nameWrites Prefix.messagePlan Prefix.inputAssignments
    rfl
  simp only [RustSignature.reference,WordDigits.recovered,erased,
    HistoricalCompact.Portable.PathVector.project,HistoricalCompact.Portable.PathReader.recover,
    Prefix.signerPlan,Prefix.replaceFirst,Prefix.packWords,RustSignature.nameBytes,
    words,pairLimbs,pred,header]

theorem worker_schedule (b : State) (p : RustPaths.Path) (named : Std.Array U64 4#usize)
    (present : p.finalizer = some named)
    (id : Bytes) (key : b.key = NativePlan.keyOf id) (start : b.next = 0#usize)
    {r e : RustEval.Row → ScalarBridge.E} (record : RustEval.Recorded r e [] b.sink) :
    ∃ out : State, ∃ commands : List RustEval.Command,
      namedRoot eval b (workerPath p) = .ok out ∧
      out.next.val = 561 ∧
      RustEval.run b.sink commands = .ok out.sink ∧
      RustEval.Recorded r e (commands.foldl RustEval.emit []) out.sink ∧
      RustCall.planned out.next (commands.foldl RustEval.emit []) =
        Prefix.signerPlan id (Prefix.packWords (Compact.Portable.PathWords.limbs p.pk))
          (Prefix.packWords (Compact.Portable.PathWords.limbs named))
          (Prefix.packWords (Compact.Portable.PathWords.limbs p.digest ++
            (p.messages.val.map Compact.Portable.PathWords.limbs).flatten)) := by
  obtain ⟨out,commands,success,count,_,wiring,audit,plan⟩ :=
    reference_schedule b (erased p) named id key start record
  rw [reference_plan] at plan
  rw [workerPath,present]
  exact ⟨out,commands,success,count,wiring,audit,plan⟩


theorem admitted_finalizer {ctx : RustInstance.Instance} {st rows hints : Bytes}
    (formed : Instance.Matches ctx st rows hints) (p : RustPaths.Path) (selected : p ∈ ctx.paths.val) :
    ∃ finalizer, p.finalizer = some finalizer := by
  let asBytes := Compact.Portable.PathVector.project p
  have mem : asBytes ∈ Compact.Portable.PathVector.view ctx.paths :=
    List.mem_map_of_mem selected
  rw [formed.paths,Compact.Portable.PathReader.model] at mem
  obtain ⟨⟨seat,rank⟩,_,same⟩ := List.mem_map.mp mem
  have someName := congrArg Compact.Portable.PathReader.Path.finalizer same
  cases h : p.finalizer with
  | none =>
    simp [asBytes,Compact.Portable.PathVector.project,Compact.Portable.PathReader.decode,h] at someName
  | some finalizer => exact ⟨finalizer,rfl⟩

theorem from_path (id : Bytes) (p : RustPaths.Path) (named : Std.Array U64 4#usize)
    (present : p.finalizer = some named) :
    Prefix.fromPath id (Compact.Portable.PathVector.project p) =
      some (RustSignature.reference id (erased p) named) := by
  rw [reference_plan]
  have len : (Compact.Portable.PathWords.limbs named).length = 4 := by
    simp [Compact.Portable.PathWords.limbs]
  simp [Prefix.fromPath,Compact.Portable.PathVector.project,present,len]

theorem restore_key (key : Std.Array U64 4#usize) :
    key = NativePlan.keyOf (Prefix.packWords (Compact.Portable.PathWords.limbs key)) := by
  apply (Std.Array.eq_iff _ _).mpr
  have inject : Function.Injective (List.map (fun w : U64 => w.val)) :=
    List.map_injective_iff.mpr (fun _ _ h => UScalar.eq_of_val_eq h)
  apply inject
  have words : DigestWindow.words 4 (Prefix.packWords (Compact.Portable.PathWords.limbs key)) =
      HistoricalCompact.Portable.PathWords.limbs key := by
    have this := wordsName _ (limb_bound key)
    have len : (HistoricalCompact.Portable.PathWords.limbs key).length = 4 := by
      simp [HistoricalCompact.Portable.PathWords.limbs]
    rw [len] at this
    simpa only [HistoricalCompact.Portable.PathWords.limbs,Compact.Portable.PathWords.limbs,
      Prefix.packWords,nameBytes] using this
  change HistoricalCompact.Portable.PathWords.limbs key =
    HistoricalCompact.Portable.PathWords.limbs (NativePlan.keyOf _)
  rw [WordDigits.key_words]
  exact words.symm


theorem constructed_schedule {ctx : RustInstance.Instance} {st rows hints : Bytes}
    (formed : Instance.Matches ctx st rows hints) (p : RustPaths.Path) (selected : p ∈ ctx.paths.val)
    (b : State) (key : b.key = ctx.key) (start : b.next = 0#usize)
    {r e : RustEval.Row → ScalarBridge.E} (record : RustEval.Recorded r e [] b.sink) :
    ∃ out : State, ∃ commands : List RustEval.Command,
      namedRoot eval b (workerPath p) = .ok out ∧
      out.next.val = 561 ∧
      RustEval.run b.sink commands = .ok out.sink ∧
      RustEval.Recorded r e (commands.foldl RustEval.emit []) out.sink ∧
      Prefix.fromPath (Prefix.packWords (Solver.input ctx).key)
        (Compact.Portable.PathVector.project p) =
        some (RustCall.planned out.next (commands.foldl RustEval.emit [])) := by
  obtain ⟨named,hn⟩ := admitted_finalizer formed p selected
  have eq : b.key = NativePlan.keyOf (Prefix.packWords (Solver.input ctx).key) :=
    key.trans (restore_key ctx.key)
  obtain ⟨out,commands,success,count,_,wiring,audit,plan⟩ :=
    reference_schedule b (erased p) named _ eq start record
  have exactRun : namedRoot eval b (workerPath p) = .ok out := by
    rw [workerPath,hn]
    exact success
  refine ⟨out,commands,exactRun,count,wiring,audit,?_⟩
  rw [plan]
  exact from_path _ p named hn

end NamedRoster.Signer
