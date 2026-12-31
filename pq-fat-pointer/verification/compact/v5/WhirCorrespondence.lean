module
public import WhirClose

/-!
The isolated standalone WHIR suffix. This is conditional on the named
component contracts, a completed structural tape, and the state delivered
by the equations prefix. A successful Rust return must reproduce the
first pass's entire Read. Both rejection sites are kept distinct.
-/
@[expose] public section
namespace Compact.Portable.WhirHost
open Aeneas Aeneas.Std Result WP FlatSpec FlatProtocol FlatProtocol.Algebra
open WhirDispatch RustChecked ScalarBridge WhirArithmetic WhirReads WhirDimensions
open RustWhirConfig.whir
set_option maxHeartbeats 1800000
set_option maxRecDepth 2300

variable {S Err P D Q W : Type}
variable {r : Driver S Err E P D Q W} {m : Image S Err P D Q W}
variable {g : Shape} {first : Log} {basis : Weight}
variable {mu lanes : Usize} {s : S} {events : List Event}

def Agrees (m : Image S Err P D Q W) (first : Log)
    (out : Result (core.result.Result Unit Err × S)) (spec : Option (Unit × List Event)) : Prop :=
  ∃ ans t, out = ok (ans,t) ∧
    match ans with
    | .Ok _ => spec = some ((),[]) ∧ m.read t = first ∧ ∃ p ds, At m first t p ds []
    | .Err e => spec = none ∧
      ((e = m.badRows ∧ ∃ rest p ds, At m first t p ds rest) ∨
       (e = m.badTerminal ∧ m.read t = first ∧ ∃ p ds, At m first t p ds []))

private theorem split_level {vs : List FlatProtocol.Level} {v : FlatProtocol.Level} {i : Nat}
    (atIndex : (levels g).drop i = v::vs) :
    (levels g)[i]? = some v ∧ (levels g).drop (i+1) = vs := by
  have hv : (levels g)[i]? = some v := by
    simpa only [List.getElem?_drop,Nat.add_zero] using
      (show ((levels g).drop i)[0]? = some v by rw [atIndex]; rfl)
  obtain ⟨bound,_⟩ := List.getElem?_eq_some_iff.mp hv
  rw [List.drop_eq_getElem_cons bound] at atIndex
  exact ⟨hv,(List.cons.inj atIndex).2⟩

theorem plan_correct (reader : Reads r m g first) (ops : Equations r m g first basis)
    (valid : ShapeAt g mu lanes) (vs : List FlatProtocol.Level) (expected : Bytes)
    (tape : Tape m.authorized vs expected events) (i : Nat)
    (atIndex : (levels g).drop i = vs) (point : Point) (ds : List Pending) (glue : List Weight)
    (claim : E) (root : D) (hd : m.digest root = expected)
    (cur : At m first s point ds events) (hp : point.length = before i)
    (history : Tracks g.mu ds glue) (length : ds.length = 2*i) :
    Agrees m first (plan r mu lanes vs claim root s)
      ((WhirReads.run vs (scalar claim) point glue basis).run events) := by
  induction tape generalizing i s point ds glue claim root with
  | @advance v vs digest events post rest rounds a more layer_ok reads bound later ih =>
    obtain ⟨hv,hvs⟩ := split_level atIndex
    have fit := (WhirDimensions.dimensions valid hv).1
    rw [←hd] at bound
    obtain ⟨x,d,t,ds',step,raised,digestEq,next,len,track,size⟩ :=
      advance_one reader ops valid hv fit cur hp history length claim root more layer_ok a reads bound
    have recursive := ih (i+1) hvs _ ds' _ x d digestEq next len track size
    rw [WhirReads.next v vs _ _ _ _ _ _ _ _ a more layer_ok reads,←raised]
    simp only [plan,dite_eq_left fit,more,Bool.false_eq_true,ite_false,PhasePlan.chain,step,
      bind_ok,uncurry_apply_pair]
    exact recursive
  | @close v digest events post rounds a last layer_ok reads bound =>
    obtain ⟨hv,_⟩ := split_level atIndex
    have fit := (WhirDimensions.dimensions valid hv).1
    rw [←hd] at bound
    obtain ⟨t,call,seen⟩ :=
      close_exact reader ops valid hv fit cur hp history claim root last layer_ok a reads bound
    rw [WhirReads.last v [] _ _ _ _ _ _ _ a last layer_ok reads]
    simp only [plan,dite_eq_left fit,last,ite_true]
    refine ⟨_,t,call,?_⟩
    cases rows : matchesRows a v (rounds.map Round.t) with
    | false =>
      simp only [rows,Bool.false_eq_true,ite_false] at seen
      exact ⟨rfl,Or.inl ⟨rfl,a.last,seen⟩⟩
    | true =>
      simp only [rows,ite_true] at seen
      obtain ⟨p,ds,finish⟩ := seen
      have eq := finish.seen.complete
      cases final : terminal a (point ++ rounds.map Round.t) glue basis (fold rounds (scalar claim)) with
      | false => exact ⟨rfl,Or.inr ⟨rfl,eq,p,ds,finish⟩⟩
      | true => exact ⟨rfl,eq,p,ds,finish⟩

theorem equations (reader : Reads r m g first) (ops : Equations r m g first basis)
    (valid : ShapeAt g mu lanes) (cfg : WhirConfig) (config : ReaderWhirConfig.agrees g.mu cfg)
    (claim : E) (root : D) (tape : Tape m.authorized (levels g) (m.digest root) events)
    (cur : At m first s [] [] events) :
    Agrees m first (Run r s mu lanes claim root cfg)
      ((Algebra.whir g (scalar claim) basis).run events) := by
  rw [dispatch g cfg valid.range config,←WhirReads.start]
  exact plan_correct reader ops valid _ _ tape 0 rfl [] [] [] claim root rfl cur rfl (empty _) rfl

/-- Projection at the WHIR return, before the enclosing finish callback.
    Finish has its own proof of complete consumption. -/
def recorded (m : Image S Err P D Q W)
    (out : Result (core.result.Result Unit Err × S)) : Result (Option Log) := do
  let (answer,t) ← out
  match answer with
  | .Ok _ => ok (some (m.read t))
  | .Err _ => ok none

theorem Agrees.stored {out : Result (core.result.Result Unit Err × S)}
    {spec : Option (Unit × List Event)} (ok : Agrees m first out spec)
    (raw : Bytes) (es : List Event)
    (kept : ReadStore.represents ReadStore.capture raw first es) :
    recorded m out ⦃ now => Compact.Portable.Reads (ReadStore.represents ReadStore.capture raw)
      now (if Compact.exhausted spec then some es else none) ⦄ := by
  obtain ⟨(_|_),t,rfl,h⟩ := ok
  · obtain ⟨eq,head,_⟩ := h
    simp only [recorded,bind_ok,uncurry_apply_pair,eq,Compact.exhausted,ite_true,head,spec_ok]
    exact ⟨es,rfl,kept⟩
  · obtain ⟨eq,_⟩ := h
    simp only [recorded,bind_ok,uncurry_apply_pair,eq,Compact.exhausted,Bool.false_eq_true,
      ite_false,spec_ok]
    rfl

/-- From the retained first-pass relation to the checked standalone
    suffix, on every permitted signer count. The captures are over the
    whole pass, including the prefix before this suffix starts. -/
theorem signers (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024)
    (hm : mu.val = (shape k).mu) (hw : lanes.val = (shape k).lanes)
    (reader : Reads r m (shape k) first) (ops : Equations r m (shape k) first basis)
    (claim : E) (root : D) (tape : Tape m.authorized (levels (shape k)) (m.digest root) events)
    (cur : At m first s [] [] events) (raw : Bytes) (earlier : List Event)
    (kept : ReadStore.represents ReadStore.capture raw first (earlier ++ events)) :
    derive_config mu 1#usize ⦃ out => ∃ cfg, out = core.result.Result.Ok cfg ∧
      let run := Run r s mu lanes claim root cfg
      let spec := (Algebra.whir (shape k) (scalar claim) basis).run events
      Agrees m first run spec ∧
      recorded m run ⦃ now => Compact.Portable.Reads (ReadStore.represents ReadStore.capture raw)
        now (if Compact.exhausted spec then some (earlier ++ events) else none) ⦄ ⦄ := by
  apply spec_mono (ReaderWhirConfig.derive_signer k lo hi mu hm)
  rintro out ⟨cfg,h,config,_⟩
  obtain ⟨range,width⟩ := ReaderLevel.signer_bounds k lo hi
  have agreement := equations reader ops ⟨range,width,hm,hw⟩ cfg config claim root tape cur
  exact ⟨cfg,h,agreement,agreement.stored raw _ kept⟩

end Compact.Portable.WhirHost
