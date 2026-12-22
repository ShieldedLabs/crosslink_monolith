module
import all Init.Control.State
import all Init.Control.Option
import all TapeSchedule
public import NativeOuter

/-!
The production first pass with the short v5.rs wrappers modeled in Lean.
The Merkle authentication obligation is explicit. The independent second
pass and the native implementation of the hash remain separate obligations.
-/
@[expose] public section
namespace Compact.Portable.NativeWalk
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol ReaderNonce ReaderTranscript RustNonce NativeHandoff NativePhase
set_option maxHeartbeats 1300000
set_option maxRecDepth 2000

variable {E : Type}

/-- In addition to the checked shape bounds, reserve one slot per 24
    mandatory front bytes. Each opening must first pay a 24-byte nonce. -/
theorem capacity (g : Shape) (range : 18 ≤ g.mu ∧ g.mu ≤ 30)
    (width : 1 ≤ g.lanes ∧ g.lanes ≤ 64) : FrontReader.remaining g / 24 ≤ Usize.max := by
  have one (v : FlatProtocol.Level) (hv : v ∈ levels g) : cost v ≤ 1320 := by
    obtain ⟨i,eq⟩ := List.mem_iff_getElem?.mp hv
    have final := (ReaderLevel.level_bounds g i v range width eq).2.2.2.2.2.2
    have folds : v.folds ≤ 6 := by
      obtain ⟨x,_,rfl⟩ := List.mem_map.mp hv
      change (if x.2 = 0 then 6 else 4) ≤ 6
      split <;> decide
    unfold cost
    split
    · rename_i last
      have rem := (final last).1
      have pow : 2^v.remaining ≤ 2^5 := Nat.pow_le_pow_right (by decide) rem
      omega
    · omega
  have sum (vs : List FlatProtocol.Level) (ok : ∀ v ∈ vs, v ∈ levels g) :
      NativeOuter.total vs ≤ 1320 * vs.length := by
    induction vs with
    | nil => simp [NativeOuter.total]
    | cons v vs ih =>
      have a := one v (ok _ (by simp))
      have b := ih (fun w hw => ok w (List.mem_cons_of_mem _ hw))
      simp only [NativeOuter.total,List.map_cons,List.sum_cons,List.length_cons] at b ⊢
      omega
  have len : (levels g).length ≤ 6 := by
    have h := (ReaderLevel.query_bounds _ range).1
    simp only [levels,List.length_map,List.length_zipIdx]
    omega
  rw [← NativeOuter.budget]
  have bound := sum (levels g) (fun _ h => h)
  have fit : 330 ≤ Usize.max := by scalar_tac
  omega

/-- Enough front space when available, otherwise the precise upper bound
    even if the suffix stopped during the front portion. -/
theorem limit (g : Shape) (p : Slice U8) (iv seed : Root) (d : Bytes) (c : Cursor)
    (run : (FrontReader.reference g).run (initial g iv seed p) = some (d,c)) :
    c.front.length ≤ FrontReader.remaining g := by
  cases eq : (TapeOod.opening g.mu).run (initial g iv seed p) with
  | none => simp [FrontReader.reference,eq] at run
  | some pair =>
    obtain ⟨root,b⟩ := pair
    have size := (TapeSchedule.opening_step g.mu _ _ _ eq).1
    cases rest : (TapeSchedule.body g).run b with
    | none => simp [FrontReader.reference,eq,rest] at run
    | some pair =>
      obtain ⟨_,z⟩ := pair
      simp [FrontReader.reference,eq,rest] at run
      obtain ⟨_,rfl⟩ := run
      have used := (TapeSchedule.body_step g _ _ _ rest).1
      change _ + FrontReader.prefixCost g = _ at used
      have bound : (initial g iv seed p).front.length ≤ frontBytes g := by
        simp [initial,TapeOod.initial]
      have decomp := FrontReader.cost_decomposition g
      omega

def finish (t : T) : Result (Option transcript.Read) := do
  let r ← transcript.Transcript.finish t
  match r with
  | .Err _ => ok none
  | .Ok x => ok (some x)

/-- Zero remaining front bytes preclude a delayed mismatch. The actual
    finish additionally checks that the entire suffix has been consumed. -/
theorem finish_exact (tail : Bytes) (t : T) (c : Cursor) (a : At tail 0 t c) :
    finish t ⦃ out => Reads (ReadStore.represents ReadStore.capture tail) out
      (TapeOod.finish (some ((),c))) ⦄ := by
  rw [finish,ReaderTranscript.finish_window t c a.state.window,bind_ok]
  by_cases empty : c.front = [] ∧ c.back = []
  · have done := (a.paths (Nat.zero_le _)).done a.state.tracks
      (by rw [a.state.window.unread,empty.1,empty.2]; rfl)
    rw [ite_eq_left empty]
    simp only [spec_ok]
    exact ⟨c.events.reverse,by simp [TapeOod.finish,empty.1,empty.2,a.ready.clean,guard],done⟩
  · rw [ite_eq_right empty]
    simp [spec_ok,Reads,TapeOod.finish,a.ready.clean,guard,empty]

def header (iv seed : Root) (p : Slice U8) (log high groups mu : Usize) : Result (Reply Root) := do
  let (a,t) ← FrontReader.first iv seed p mu true
  match a with
  | .Err e => ok (.Err e,t)
  | .Ok root =>
    let (b,u) ← RustIntro.run FrontReader.introReader t log high groups
    match b with
    | .Err e => ok (.Err e,u)
    | .Ok _ => ok (.Ok root,u)

private theorem header_eq (g : Shape) (fits : IntroRoute.Fits g) (iv seed : Root)
    (p : Slice U8) (log high groups mu : Usize)
    (hl : log.val = g.logCalls) (hh : high.val = g.highLog) (hg : groups.val = g.groups) :
    header iv seed p log high groups mu =
      FrontReader.prelude g fits p iv seed mu true := by
  have fine : fitsWord g.logCalls := (Nat.le_add_left ..).trans fits.1
  have logEq : machine g.logCalls fine = log := UScalar.eq_of_val_eq hl.symm
  have highEq : machine g.highLog fits.2.1 = high := UScalar.eq_of_val_eq hh.symm
  have groupsEq : machine g.groups fits.2.2 = groups := UScalar.eq_of_val_eq hg.symm
  simp only [header,FrontReader.prelude,FrontReader.body,logEq,highEq,groupsEq]
  rfl

def checked (h : Hooks E) (bad : E) (iv seed : Root) (p : Slice U8)
    (log high groups mu lanes : Usize) (counts : Slice Usize) :
    Result (Option transcript.Read) := do
  let (opening,t) ← header iv seed p log high groups mu
  match opening with
  | .Err _ => ok none
  | .Ok root =>
    let (out,u) ← RustOuter.run (NativeOuter.adapter h bad) t root mu lanes counts
    match out with
    | .Err _ => ok none
    | .Ok _ => finish u

private theorem schedule_eq (g : Shape) :
    schedule g = (FrontReader.reference g >>= fun root =>
      TapeSchedule.levelsWalk TapeOod.opening (levels g) root) := by
  rw [← TapeSchedule.route_reference]
  simp only [TapeSchedule.route,FrontReader.reference,bind_assoc,pure_bind]

theorem checked_exact (h : Hooks E) (bad : E) (iv seed : Root) (p : Slice U8)
    (g : Shape) (fits : IntroRoute.Fits g)
    (range : 18 ≤ g.mu ∧ g.mu ≤ 30) (width : 1 ≤ g.lanes ∧ g.lanes ≤ 64)
    (log high groups mu lanes : Usize)
    (hl : log.val = g.logCalls) (hh : high.val = g.highLog)
    (hg : groups.val = g.groups) (hm : mu.val = g.mu) (hw : lanes.val = g.lanes)
    (counts : Slice Usize) (same : OuterPlan.numbers counts = queries g.mu)
    (rows : NativeOuter.Authenticates h (bytes p) g) :
    checked h bad iv seed p log high groups mu lanes counts ⦃ out =>
      Reads (ReadStore.represents ReadStore.capture (bytes p)) out
        (TapeOod.finish ((schedule g).run (initial g iv seed p))) ⦄ := by
  obtain ⟨⟨opening,t⟩,eq,post⟩ := found (FrontReader.prelude_exact g fits p iv seed mu hm true)
  rw [checked,header_eq g fits iv seed p log high groups mu hl hh hg,eq,bind_ok,uncurry_apply_pair]
  simp only [schedule_eq]
  cases opening with
  | Err e =>
    obtain ⟨_,stop⟩ := post
    simp [spec_ok,Reads,TapeOod.finish,stop]
  | Ok root =>
    obtain ⟨c,run,s,q,empty,_,mode⟩ := post
    have start : At (bytes p) (FrontReader.remaining g + 0) t c := by
      rw [Nat.add_zero]
      refine ⟨s,q,mode,limit g p iv seed _ c run,?_,fun _ =>
        ReadStore.after_prelude g p iv seed true run s empty⟩
      change t.read.openings.val = [] at empty
      simpa only [empty,List.length_nil,Nat.zero_add] using capacity g range width
    have loop := NativeOuter.run h bad _ g mu lanes hm hw range width rows counts same root
    obtain ⟨⟨r,u⟩,step,result⟩ := found (loop t c 0 start)
    simp only [step,bind_ok,uncurry_apply_pair]
    cases r with
    | Err e =>
      change (TapeSchedule.levelsWalk TapeOod.opening (levels g) (digest root)).run c = none at result
      simp [spec_ok,Reads,run,← show digest root = bytes root.to_slice from rfl,result,TapeOod.finish]
    | Ok x =>
      obtain ⟨d,account,agree,_⟩ := result
      rcases agree with agrees | ⟨_,short⟩
      · change (TapeSchedule.levelsWalk TapeOod.opening (levels g) (digest root)).run c =
          some ((),d) at agrees
        simpa [run,← show digest root = bytes root.to_slice from rfl,agrees] using
          finish_exact _ u d account
      · exact False.elim ((Nat.not_lt_zero _) short)

/-- Model the production v5 walk and the enclosing Result::ok(). The
    initial domain digest is explicit to separate its native implementation
    from the correspondence for the ordered reads. -/
def first (h : Hooks E) (bad : E) (iv : Root) (n : Usize) (seed : Root) (p : Slice U8) :
    Result (Option transcript.Read) := do
  let geometry ← RustGeometry.shape n
  match geometry with
  | none => ok none
  | some (log,_,groups,high,mu,lanes) =>
    let table ← RustWhirConfig.whir.whir_queries mu 1#usize
    match table with
    | none => ok none
    | some counts => checked h bad iv seed p log high groups mu lanes counts

/-- The only callback assumption concerns Merkle authentication at
    reachable levels. Malformed and truncated suffixes are included. -/
theorem first_exact (h : Hooks E) (bad : E) (iv : Root) (ivEq : rootBytes iv = Hash.domain marker)
    (n : Usize) (seed : Root) (p : Slice U8)
    (auth : 1 ≤ n.val → n.val ≤ 1024 → NativeOuter.Authenticates h (bytes p) (shape n.val)) :
    first h bad iv n seed p ⦃ out =>
      Reads (ReadStore.represents ReadStore.capture (bytes p)) out
        (readFrom n.val (rootBytes seed) (bytes p)) ⦄ := by
  obtain ⟨raw,eq,same⟩ := found (ReaderGeometry.shape_exact n)
  rw [first,eq,bind_ok]
  by_cases valid : 1 ≤ n.val ∧ n.val ≤ 1024
  · rw [ReaderGeometry.expected,ite_eq_left valid] at same
    obtain ⟨range,width⟩ := ReaderLevel.signer_bounds n.val valid.1 valid.2
    cases raw with
    | none => contradiction
    | some data =>
      obtain ⟨log,block,groups,high,mu,lanes⟩ := data
      have geometry := Option.some.inj same
      have hm : mu.val = (shape n.val).mu := congrArg Shape.mu geometry
      obtain ⟨counts,lookup,table⟩ := NativeSchedule.lookup_exact _ range
      have fits : fitsWord (shape n.val).mu := range.2.trans (by scalar_tac)
      rw [NativeSchedule.lookup,dite_eq_left fits,
        show machine (shape n.val).mu fits = mu from UScalar.eq_of_val_eq hm.symm] at lookup
      have law := checked_exact h bad iv seed p (shape n.val)
        (IntroRoute.shape_fits n.val valid.1 valid.2) range width log high groups mu lanes
        (congrArg Shape.logCalls geometry) (congrArg Shape.highLog geometry)
        (congrArg Shape.groups geometry) hm (congrArg Shape.lanes geometry)
        counts table (auth valid.1 valid.2)
      simpa [lookup,bind_ok,readFrom,FlatProtocol.replay,initial,ivEq,TapeOod.initial,
        TapeOod.finish,guard,valid,range.1,range.2,width.2] using law
  · simp [ReaderGeometry.expected,valid] at same
    subst raw
    simp [spec_ok,Reads,readFrom,FlatProtocol.replay,guard,valid]

/-- The precise first field of ReadStore.Corresponds. This theorem does
    not discharge the second pass or identify native hashing with the
    independent domain digest. -/
theorem first_corresponds (h : Hooks E) (bad : E) (iv : Root)
    (ivEq : rootBytes iv = Hash.domain marker)
    (auth : ∀ k, 1 ≤ k → k ≤ 1024 → ∀ p : Slice U8,
      NativeOuter.Authenticates h (bytes p) (shape k))
    (n : Usize) (seed : Root) (p : Slice U8) :
    NativeSchedule.replay n seed p ⦃ es =>
      first h bad iv n seed p ⦃ out =>
        Reads (ReadStore.represents ReadStore.capture (bytes p)) out es ⦄ ⦄ := by
  apply spec_mono (NativeSchedule.replay_exact n seed p)
  rintro _ rfl
  exact first_exact h bad iv ivEq n seed p (fun lo hi => auth n.val lo hi p)

end Compact.Portable.NativeWalk
