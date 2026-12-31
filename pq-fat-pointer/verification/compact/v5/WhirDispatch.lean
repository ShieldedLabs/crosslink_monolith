module
import all TapeBufferReader
public import CompactAgreement
public import RustChecked.Funs
public import ReaderWhirConfig
public import PhasePlan

/-! Correspondence of the checked equation controller's indexed loop and
    exact arguments with the independently specified level list. Arbitrary
    callback errors and machine effects are retained. -/
@[expose] public section
namespace Compact.Portable.WhirDispatch
open Aeneas Aeneas.Std Result WP FlatProtocol PhasePlan
open RustWhirConfig.whir RustChecked
set_option maxHeartbeats 1350000
set_option maxRecDepth 1900

variable {S Err F P D Q W : Type}
abbrev Driver (S Err F P D Q W : Type) := checked.Reader S Err F P D Q W

/-- A v5 level determines the three machine words. -/
def Fits (v : FlatProtocol.Level) : Prop :=
  fitsWord v.folds ∧ fitsWord (v.depth - v.remaining) ∧ fitsWord v.count

instance (v : FlatProtocol.Level) : Decidable (Fits v) := by unfold Fits; infer_instance

def plan (r : Driver S Err F P D Q W) (mu lanes : Usize) :
    List FlatProtocol.Level → F → D → Op S Err Unit
  | [], _, _ => fun _ => fail .panic
  | v::vs, claim, root =>
    if h : Fits v then
      let f := machine v.folds h.1
      let rate := machine (v.depth-v.remaining) h.2.1
      let count := machine v.count h.2.2
      if v.final then
        fun s => checked.close r s claim root mu lanes (v.folds == 6) f rate count 6#usize
      else
        chain (fun s => checked.advance r s claim root mu lanes (v.folds == 6) f rate count)
          (fun next => plan r mu lanes vs next.1 next.2)
    else fun _ => fail .panic

def Run (r : Driver S Err F P D Q W) (s : S) (mu lanes : Usize)
    (claim : F) (root : D) (cfg : WhirConfig) :=
  checked.run r s mu lanes claim root cfg.folds.deref cfg.log_inv_rates.deref cfg.queries

private theorem pick (xs : Slice Usize) (i : Usize) (x : Nat)
    (atIndex : (ReaderWhirConfig.values xs)[i.val]? = some x) :
    ∃ w, xs.index_usize i = ok w ∧ w.val = x := by
  simp only [ReaderWhirConfig.values,List.getElem?_map] at atIndex
  obtain ⟨u,h,hu⟩ := Option.map_eq_some_iff.mp atIndex
  obtain ⟨bound,eq⟩ := List.getElem?_eq_some_iff.mp h
  obtain ⟨w,call,hw⟩ := TapeBufferReader.found (Slice.index_usize_spec xs i bound)
  exact ⟨w,call,by rw [hw,eq]; exact hu⟩

private theorem deref (xs : alloc.vec.Vec Usize) : ReaderWhirConfig.values xs.deref = ReaderWhirConfig.words xs := by
  unfold ReaderWhirConfig.values ReaderWhirConfig.words
  rw [alloc.vec.Vec.deref,Slice.from_val]

private theorem get (g : Shape) (cfg : WhirConfig)
    (ok : ReaderWhirConfig.agrees g.mu cfg)
    (i : Usize) (v : FlatProtocol.Level) (atLevel : (levels g)[i.val]? = some v) :
    ∃ h : Fits v,
      cfg.folds.deref.index_usize i = Result.ok (machine v.folds h.1) ∧
      cfg.log_inv_rates.deref.index_usize i =
        Result.ok (machine (v.depth-v.remaining) h.2.1) ∧
      cfg.queries.index_usize i = Result.ok (machine v.count h.2.2) := by
  obtain ⟨count,fold,rate⟩ := ok.indexed i.val v atLevel
  obtain ⟨n,qn,hn⟩ := pick cfg.queries i _ count
  obtain ⟨f,qf,hf⟩ := pick cfg.folds.deref i v.folds (by rw [deref]; exact fold)
  have rateAt : (ReaderWhirConfig.words cfg.log_inv_rates)[i.val]? =
      some (v.depth-v.remaining) := by
    obtain ⟨k,hk,e⟩ := Option.map_eq_some_iff.mp rate
    rw [hk,show v.depth-v.remaining = k by omega]
  obtain ⟨a,qa,ha⟩ := pick cfg.log_inv_rates.deref i (v.depth-v.remaining) (by rw [deref]; exact rateAt)
  have h : Fits v := by
    unfold Fits fitsWord
    rw [←hf,←ha,←hn]
    scalar_tac
  exact ⟨h, qf.trans (congrArg Result.ok (UScalar.eq_of_val_eq hf)),
    qa.trans (congrArg Result.ok (UScalar.eq_of_val_eq ha)),
    qn.trans (congrArg Result.ok (UScalar.eq_of_val_eq hn))⟩

theorem profile (g : Shape) (i : Nat) (v : FlatProtocol.Level)
    (hv : (levels g)[i]? = some v) :
    v.folds = (if i = 0 then 6 else 4) ∧ v.remaining = g.mu - (6 + 4*i) ∧
    v.depth = v.remaining + (1+3*i) ∧ v.words = (if i = 0 then g.lanes else 48) ∧
    v.final = (i+1 == (queries g.mu).length) := by
  simp only [levels,List.getElem?_map,List.getElem?_zipIdx] at hv
  cases hc : (queries g.mu)[i]? with
  | none => simp [hc] at hv
  | some c =>
    simp only [hc,Option.map_some,Nat.zero_add,Option.some.injEq] at hv
    subst v
    exact ⟨rfl,rfl,rfl,rfl,rfl⟩

private theorem first_folds (g : Shape) (cfg : WhirConfig)
    (range : 18 ≤ g.mu ∧ g.mu ≤ 30) (a : ReaderWhirConfig.agrees g.mu cfg) :
    cfg.folds.deref.index_usize 0#usize = ok 6#usize := by
  have nz : 0 < (queries g.mu).length := by
    have h := (ReaderLevel.query_bounds _ range).1
    omega
  have eq : (ReaderWhirConfig.words cfg.folds)[0]? = some 6 := by
    have h := a.2.1
    unfold ReaderWhirConfig.tracks at h
    simp only [h,List.getElem?_map,List.getElem?_range nz,Option.map_some]
    rfl
  obtain ⟨w,h,hv⟩ := pick cfg.folds.deref 0#usize 6 (by rw [deref]; exact eq)
  exact h.trans (congrArg Result.ok (UScalar.eq_of_val_eq hv))

private theorem loop (g : Shape) (cfg : WhirConfig)
    (range : 18 ≤ g.mu ∧ g.mu ≤ 30) (a : ReaderWhirConfig.agrees g.mu cfg)
    (r : Driver S Err F P D Q W) (mu lanes last i : Usize)
    (hl : last.val + 1 = (queries g.mu).length) (hi : i.val ≤ last.val)
    (s : S) (claim : F) (root : D) :
    checked.run_loop r s mu lanes claim root cfg.folds.deref cfg.log_inv_rates.deref
      cfg.queries last i =
      plan r mu lanes ((levels g).drop i.val) claim root s := by
  have len : (levels g).length = (queries g.mu).length := by simp [levels]
  have pos : i.val < (levels g).length := by omega
  let v := (levels g)[i.val]
  have hv : (levels g)[i.val]? = some v := List.getElem?_eq_getElem pos
  obtain ⟨fits,ff,fr,fc⟩ := get g cfg a i v hv
  obtain ⟨hf,_,_,_,ht⟩ := profile g i.val v hv
  have start : decide (i = 0#usize) = (v.folds == 6) := by
    rw [hf]
    by_cases h : i.val = 0
    · have h0 : i = 0#usize := UScalar.eq_of_val_eq h
      simp [h0]
    · have h0 : i ≠ 0#usize := fun e => h (congrArg UScalar.val e)
      simp [h,h0]
  rw [checked.run_loop,List.drop_eq_getElem_cons pos,plan,dite_eq_left fits]
  split
  · have lt : i.val < last.val := by scalar_tac
    have final : v.final = false := by rw [ht]; simp [show i.val+1 ≠ (queries g.mu).length by omega]
    dsimp only [v] at final
    obtain ⟨j,increment,step⟩ := TapeBufferReader.found
      (Usize.add_spec (x := i) (y := 1#usize) (by scalar_tac))
    change j.val = i.val + 1 at step
    simp only [ff,fr,fc,bind_ok,start,final,Bool.false_eq_true,ite_false,chain]
    apply congrArg (Aeneas.Std.bind (checked.advance r s claim root mu lanes
      (v.folds == 6) (machine _ fits.1) (machine _ fits.2.1) (machine _ fits.2.2)))
    funext answer
    rcases answer with ⟨(⟨claim',root'⟩|_),s'⟩
    · simp only [uncurry_apply_pair,increment,bind_ok]
      rw [←step]
      exact loop g cfg range a r mu lanes last j hl (by omega) s' claim' root'
    · rfl
  · have same : last = i := UScalar.eq_of_val_eq (by scalar_tac)
    subst last
    have final : v.final = true := by rw [ht]; simp [hl]
    dsimp only [v] at final
    simp only [ff,fr,fc,first_folds g cfg range a,bind_ok,start,final,ite_true]
    rfl
termination_by last.val - i.val
decreasing_by omega

/-- No assumptions on callbacks. The schedule matches all successful,
    rejected, faulting and diverging executions, retaining their effects. -/
theorem dispatch (g : Shape) (cfg : WhirConfig)
    (range : 18 ≤ g.mu ∧ g.mu ≤ 30) (a : ReaderWhirConfig.agrees g.mu cfg)
    (r : Driver S Err F P D Q W) (mu lanes : Usize) (s : S) (claim : F) (root : D) :
    Run r s mu lanes claim root cfg = plan r mu lanes (levels g) claim root s := by
  have eq : cfg.folds.deref.len.val = (queries g.mu).length := by
    change cfg.folds.deref.val.length = _
    rw [alloc.vec.Vec.deref,Slice.from_val]
    exact a.2.1.size
  have nz : 1 ≤ cfg.folds.deref.len.val := by
    have h := (ReaderLevel.query_bounds _ range).1
    omega
  obtain ⟨last,sub,hl,_⟩ := TapeBufferReader.found
    (Usize.sub_spec (x := cfg.folds.deref.len) (y := 1#usize) nz)
  change last.val = cfg.folds.deref.len.val - 1 at hl
  simp only [Run,checked.run,sub,bind_ok]
  exact loop g cfg range a r mu lanes last 0#usize (by omega) (Nat.zero_le _) s claim root

/-- Real v5 configuration derivation, for every permitted signer count. -/
theorem signers (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024)
    (mu lanes : Usize) (hm : mu.val = (shape k).mu)
    (r : Driver S Err F P D Q W) :
    derive_config mu 1#usize ⦃ out => ∃ cfg, out = core.result.Result.Ok cfg ∧
      ReaderWhirConfig.agrees (shape k).mu cfg ∧
      ∀ s claim root, Run r s mu lanes claim root cfg =
        plan r mu lanes (levels (shape k)) claim root s ⦄ := by
  apply spec_mono (ReaderWhirConfig.derive_signer k lo hi mu hm)
  rintro out ⟨cfg,e,a,_⟩
  exact ⟨cfg,e,a,dispatch _ cfg (ReaderLevel.signer_bounds k lo hi).1 a r mu lanes⟩

end Compact.Portable.WhirDispatch
