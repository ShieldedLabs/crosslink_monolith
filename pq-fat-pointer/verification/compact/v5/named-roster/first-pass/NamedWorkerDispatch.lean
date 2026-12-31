module
public import NamedWorkerEvaluate
public import SignerDispatch

@[expose] public section
namespace NamedRoster.Signer
open Aeneas Aeneas.Std Result ScalarBridge
open FlatSpec HistoricalProtocol.Algebra
open RustEval RustEval.Lookup RustEval.Window FatPointer.Wiring
open scoped FlatTranspose
noncomputable section
set_option maxHeartbeats 1300000

abbrev Job := RustPaths.Path × Nat

/-- Rayon enumerates before distributing the jobs, so the original ordinal
    remains attached to each path even if jobs run or join out of order. -/
def dispatched (m : Machine) (ctx : RustInstance.Instance)
    (selector cols reversed : NativeWire.Point) : SignerDispatch.Run Job :=
  work m ctx (NativeWire.expected (NativeWire.elems selector))
    (NativeWire.expected (NativeWire.elems reversed))
    (LinkRun.asColumns (NativeWire.point cols))

theorem fold_exact (m : Machine) (ctx : RustInstance.Instance) (p q : List E) (cols : Col → E)
    (jobs : List Job) (pieces : List Piece) (ts : List Evaluation)
    (workPairs : List.Forall₂ (corresponds ctx p q) jobs pieces)
    (outPairs : List.Forall₂ (fun piece t => execute p q piece = ok t) pieces ts)
    (minP : 10 ≤ p.length) (minQ : 10 ≤ q.length)
    (bounds : ∀ job ∈ jobs, 561*(job.2+1) ≤ 2^p.length ∧ 561*(job.2+1) ≤ 2^q.length) :
    SignerDispatch.fold (work m ctx (NativeWire.expected p) (NativeWire.expected q) cols) jobs =
      merge cols ts := by
  induction workPairs generalizing ts with
  | nil => cases outPairs; rfl
  | @cons job piece jobs pieces same rest ih =>
    cases outPairs with
    | @cons _ t _ ts value more =>
      have fit := bounds job (by simp)
      have eq := work_exact m ctx p q cols job piece t same value minP minQ fit.1 fit.2
      rw [SignerDispatch.cons,eq,LinkRun.observe_ok,
        ih ts more (fun j hj => bounds j (by simp [hj]))]
      rfl

theorem leaf_total (m : Machine) (ctx : RustInstance.Instance) (p q : List E) (cols : Col → E)
    (jobs : List Job) (pieces : List Piece) (ts : List Evaluation)
    (workPairs : List.Forall₂ (corresponds ctx p q) jobs pieces)
    (outPairs : List.Forall₂ (fun piece t => execute p q piece = ok t) pieces ts)
    (minP : 10 ≤ p.length) (minQ : 10 ≤ q.length)
    (bounds : ∀ job ∈ jobs, 561*(job.2+1) ≤ 2^p.length ∧ 561*(job.2+1) ≤ 2^q.length) :
    ∀ job ∈ jobs, ∃ out, work m ctx (NativeWire.expected p) (NativeWire.expected q) cols job = ok out := by
  induction workPairs generalizing ts with
  | nil => simp
  | @cons job piece jobs pieces h _ ih =>
    cases outPairs with
    | @cons _ t _ ts value more =>
      intro x hx
      rcases List.mem_cons.mp hx with rfl | tail
      · exact ⟨_, work_exact m ctx p q cols x piece t h value minP minQ
          (bounds x (by simp)).1 (bounds x (by simp)).2⟩
      · exact ih ts more (fun j hj => bounds j (by simp [hj])) x tail

theorem dispatch_agrees {ctx : RustInstance.Instance} {st rows hints : Bytes}
    (formed : Instance.Matches ctx st rows hints) (m : Machine)
    (selector cols reversed : NativeWire.Point)
    (nMax : ctx.paths.val.length ≤ 1024)
    (selectorSize : selector.val.length = (HistoricalProtocol.shape ctx.paths.val.length).logCalls)
    (reverseSize : reversed.val.length = (HistoricalProtocol.shape ctx.paths.val.length).logCalls)
    (out : NativeWire.Reply) :
    SignerDispatch.Reduced (dispatched m ctx selector cols reversed) ctx.paths.val.zipIdx out ↔
      evaluateNative m ctx selector cols reversed = ok out := by
  obtain ⟨small,big,fits⟩ := link_dimensions ctx.paths.val.length nMax
  let p := NativeWire.elems selector
  let q := NativeWire.elems reversed
  let c := LinkRun.asColumns (NativeWire.point cols)
  have sizeP : p.length = selector.val.length := by simp [p,NativeWire.elems,NativeWire.point]
  have sizeQ : q.length = reversed.val.length := by simp [q,NativeWire.elems,NativeWire.point]
  obtain ⟨_,pieces,values,_,pairs,computed,_⟩ :=
    constructed_batch formed p q c (by rwa [sizeP,selectorSize]) (by rwa [sizeQ,reverseSize])
  have bounds : ∀ job ∈ ctx.paths.val.zipIdx,
      561*(job.2+1) ≤ 2^p.length ∧ 561*(job.2+1) ≤ 2^q.length := by
    intro job mem
    have pos := List.snd_lt_of_mem_zipIdx mem
    rw [sizeP,sizeQ,selectorSize,reverseSize]
    exact ⟨by omega,by omega⟩
  have gathered := gather_exact m ctx p q c _ pieces values pairs computed
    (by rwa [sizeP,selectorSize]) (by rwa [sizeQ,reverseSize]) bounds
  have folded := fold_exact m ctx p q c _ pieces values pairs computed
    (by rwa [sizeP,selectorSize]) (by rwa [sizeQ,reverseSize]) bounds
  rw [evaluateNative,NativeWire.prepare_ok _ (selectorSize.symm ▸ big),bind_ok,
    NativeWire.prepare_ok _ (reverseSize.symm ▸ big),bind_ok,gathered,bind_ok]
  have total := leaf_total m ctx p q c _ pieces values pairs computed
    (by rwa [sizeP,selectorSize]) (by rwa [sizeQ,reverseSize]) bounds
  change SignerDispatch.Reduced (work m ctx (NativeWire.expected p) (NativeWire.expected q) c)
    ctx.paths.val.zipIdx out ↔ _
  rw [SignerDispatch.possible_iff _ _ total]
  change out = NativeWire.reply (SignerDispatch.fold
    (work m ctx (NativeWire.expected p) (NativeWire.expected q) c) ctx.paths.val.zipIdx) ↔ _
  rw [folded]
  exact ⟨fun h => congrArg ok h.symm,fun h => (Result.ok_injective h).symm⟩

end
end NamedRoster.Signer
