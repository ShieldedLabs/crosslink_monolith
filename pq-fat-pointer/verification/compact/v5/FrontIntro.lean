module
import all Init.Control.State
import all Init.Control.Option
import all TapeSchedule
public import FrontLaw
public import IntroRoute

/-!
The complete native prefix from the first commitment up to the WHIR loop.
No premise says that any callback succeeds or that the proof is well formed.
-/
@[expose] public section
namespace Compact.Portable.FrontReader
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol ReaderNonce RustNonce ReadStore ReaderTranscript
set_option maxHeartbeats 1200000
set_option maxRecDepth 1900

theorem draw_then (f : T → Result T) (g : Op) :
    IntroPlan.thenRead (liftDraw f) g = (fun t => do
      let u ← f t
      g u) := by
  funext t
  simp only [IntroPlan.thenRead,liftDraw,Aeneas.Std.bind_assoc,bind_ok,uncurry_apply_pair]

private theorem one_draw :
    IntroPlan.draws introReader 1 = introReader.sample_one := by
  funext t
  simp [IntroPlan.draws]

private def iter (n i : Nat) (w : Nat) : Walk Unit := do
  for _ in List.range' i n do
    readScalars w
    draw 1

private theorem round_loop (n i : Nat) (w : Usize) :
    Law (24*w.val*n) (IntroPlan.rounds introReader w n) (iter n i w.val) := by
  induction n generalizing i with
  | zero =>
    simpa only [iter,List.range'_zero,List.forIn_nil,pure_bind,Nat.mul_zero] using
      (show Law 0 (IntroPlan.rounds introReader w 0) (pure ()) from
        by simpa only [show IntroPlan.rounds introReader w 0 = skip from funext fun _ => rfl]
          using skip_law)
  | succ n ih =>
    have body := (batch w).seq ((draw_call 1).seq (ih (i+1)))
    rw [draw_then,one_draw] at body
    rw [Nat.mul_succ,Nat.add_comm]
    simpa only [IntroPlan.rounds,iter,List.range'_succ,List.forIn_cons,bind_assoc,pure_bind,
      Nat.zero_add] using body

theorem rounds (n : Nat) (w : Usize) :
    Law (24*w.val*n) (IntroPlan.rounds introReader w n) (FlatProtocol.rounds n w.val) := by
  simpa only [FlatProtocol.rounds,iter,_root_.Std.Legacy.Range.forIn_eq_forIn_range',
      _root_.Std.Legacy.Range.size,Nat.sub_zero,Nat.add_sub_cancel,Nat.div_one] using
    round_loop n 0 w

def cost : List IntroPlan.Call → Nat
  | [] => 0
  | .draw _ :: rest => 0 + cost rest
  | .rounds n w :: rest => 24*w.val*n + cost rest
  | .values w :: rest => 24*w.val + cost rest

def script : List IntroPlan.Call → Walk Unit
  | [] => pure ()
  | .draw n :: rest => do draw n; script rest
  | .rounds n w :: rest => do FlatProtocol.rounds n w.val; script rest
  | .values w :: rest => do readScalars w.val; script rest

theorem follow (xs : List IntroPlan.Call) :
    Law (cost xs) (IntroPlan.follow introReader xs) (script xs) := by
  induction xs with
  | nil =>
    rw [cost,script,show IntroPlan.follow introReader [] = skip from funext fun _ => rfl]
    exact skip_law
  | cons a xs ih =>
    change Law _ (fun t => IntroPlan.follow introReader (a::xs) t) _
    cases a with
    | draw n =>
      have p := (draw_call n).seq ih
      rw [draw_then] at p
      simpa only [cost,script,IntroPlan.follow] using p
    | rounds n w => simpa only [cost,script,IntroPlan.follow] using (rounds n w).seq ih
    | values w => simpa only [cost,script,IntroPlan.follow] using (batch w).seq ih


def prefixCost (g : Shape) : Nat := 24 *
  (3*g.logCalls + 28 + 3 + 2 + 16 + 64 + 2*g.highLog + 64 + 2*g.logCalls + 32 + g.groups)

/-- Apply the translated prefix controller to the real transcript methods.
    The three integer equalities connect this invocation to geometry. -/
theorem run (g : Shape) (log high groups : Usize)
    (hl : log.val = g.logCalls) (hh : high.val = g.highLog) (hg : groups.val = g.groups)
    (fits : 18 + log.val ≤ Usize.max) :
    Law (prefixCost g)
      (fun t => RustIntro.run introReader t log high groups)
      (TapeSchedule.body g) := by
  have calls := follow (IntroPlan.plan log.val high.val groups)
  have op : (fun t => RustIntro.run introReader t log high groups) =
      IntroPlan.follow introReader (IntroPlan.plan log.val high.val groups) :=
    funext fun t => IntroPlan.run_eq introReader t log high groups fits
  have same : script (IntroPlan.plan log.val high.val groups) = TapeSchedule.body g := by
    have ret : (do draw 17; pure ()) = draw 17 := by simp
    simp only [IntroPlan.plan,script,hl,hh,hg,TapeSchedule.body,ret,
      show (2#usize).val = 2 by rfl,show (3#usize).val = 3 by rfl,
      show (32#usize).val = 32 by rfl,show (64#usize).val = 64 by rfl]
  have size : cost (IntroPlan.plan log.val high.val groups) = prefixCost g := by
    simp only [IntroPlan.plan,cost,hl,hh,hg,prefixCost,
      show (2#usize).val = 2 by rfl,show (3#usize).val = 3 by rfl,
      show (32#usize).val = 32 by rfl,show (64#usize).val = 64 by rfl]
    omega
  rw [op]
  rw [same,size] at calls
  exact calls

def body (g : Shape) (h : IntroRoute.Fits g) : Op := fun t =>
  RustIntro.run introReader t (machine g.logCalls (by
    unfold fitsWord; exact (Nat.le_add_left ..).trans h.1))
    (machine g.highLog h.2.1) (machine g.groups h.2.2)

theorem body_exact (g : Shape) (h : IntroRoute.Fits g) :
    Law (prefixCost g) (body g h) (TapeSchedule.body g) :=
  run g _ _ _ rfl rfl rfl h.1

def remaining (g : Shape) : Nat := frontBytes g - (56 + prefixCost g)

theorem cost_decomposition (g : Shape) :
    frontBytes g = 56 + (prefixCost g + remaining g) := by
  have cap : 56 + prefixCost g ≤ frontBytes g := by
    simp only [frontBytes,prefixCost]
    omega
  unfold remaining
  omega

def prelude (g : Shape) (h : IntroRoute.Fits g) (p : Slice U8) (iv seed : Root)
    (n : Usize) (mode : Bool) : Result (Reply Root) := do
  let (a,t) ← first iv seed p n mode
  match a with
  | .Err e => ok (.Err e,t)
  | .Ok d =>
    let (b,u) ← body g h t
    match b with
    | .Err e => ok (.Err e,u)
    | .Ok _ => ok (.Ok d,u)

def reference (g : Shape) : Walk Bytes := do
  let d ← TapeOod.opening g.mu
  TapeSchedule.body g
  pure d

def PreludeExit (g : Shape) (iv seed : Root) (p : Slice U8) (mode : Bool)
    (out : Reply Root) : Prop :=
  let want := (reference g).run (initial g iv seed p)
  match out.1 with
  | .Err e => e = .ProofExhausted ∧ want = none
  | .Ok d => ∃ z, want = some (bytes d.to_slice,z) ∧ State out.2 z ∧
      TapeSchedule.Ready (remaining g) z ∧ out.2.read.openings.val = [] ∧
      out.2.path_bytes = 0#usize ∧ out.2.checked = mode

theorem prelude_exact (g : Shape) (fits : IntroRoute.Fits g) (p : Slice U8) (iv seed : Root)
    (n : Usize) (hn : n.val = g.mu) (mode : Bool) :
    prelude g fits p iv seed n mode ⦃ out => PreludeExit g iv seed p mode out ⦄ := by
  let c := initial g iv seed p
  have ready : TapeSchedule.Ready (56 + (prefixCost g + remaining g)) c := by
    rw [← cost_decomposition]
    exact TapeSchedule.fresh_ready _ _ _
  obtain ⟨⟨a,t⟩,go,post⟩ := found (first_exact g iv seed p n mode)
  rw [prelude,go,bind_ok,uncurry_apply_pair]
  cases a with
  | Err e =>
    obtain ⟨err,_,stop⟩ := post
    rw [hn] at stop
    rw [spec_ok]
    refine ⟨err,?_⟩
    simp [reference,stop]
  | Ok d =>
    obtain ⟨_,mid,step,st,opens,path,checked⟩ := post
    rw [hn] at step
    have enter := TapeSchedule.proceed (TapeSchedule.opening_step g.mu) ready step
    obtain ⟨⟨r,u⟩,eq,exit⟩ := found (body_exact g fits t mid (remaining g) st enter)
    simp only [eq,bind_ok,uncurry_apply_pair]
    cases r with
    | Err e =>
      obtain ⟨err,stop⟩ := exit
      rw [spec_ok]
      exact ⟨err,by simp [reference,step,stop]⟩
    | Ok x =>
      obtain ⟨z,done,state,fixed,budget⟩ := exit
      rw [spec_ok]
      have same : u.read.openings = t.read.openings := fixed.openings
      exact ⟨z,by simp [reference,step,done],state,budget,by simpa only [same] using opens,
        fixed.counter.trans path,fixed.mode.trans checked⟩

end Compact.Portable.FrontReader
