module
import all Init.Control.State
import all Init.Control.Option
import all PhysicalTape
public import PhysicalRoute
public import IntroPlan

/-!
Interpret the translated prelude over the physical transcript. Draws
cannot reject. An ordinary read error discards the unread state only at
the program boundary. The generic plan theorem retains it.
-/
@[expose] public section
namespace Compact.Portable.IntroRoute
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatProtocol PhysicalTape
set_option maxHeartbeats 1000000
set_option maxRecDepth 2048

abbrev Op := State → Result (IntroPlan.Reply State Unit)
abbrev Draw := State → Result State

def checked (f : Op) : Program Unit := primitive fun s => do
  let (a,t) ← f s
  match a with
  | .Ok _ => ok (some ((),t))
  | .Err _ => ok none

def forced (f : Draw) : Program Unit := primitive fun s => do
  let t ← f s
  ok (some ((),t))

private theorem ext {p q : Program Unit} (h : ∀ t, execute p t = execute q t) : p = q :=
  funext h

private theorem checked_then (f g : Op) :
    checked (IntroPlan.thenRead f g) = (do checked f; checked g) := by
  unfold IntroPlan.thenRead
  apply ext
  intro s
  rw [PhysicalTape.bind_run]
  simp only [checked,exec_primitive,Aeneas.Std.bind_assoc]
  apply congrArg (Aeneas.Std.bind (f s))
  apply funext
  rintro ⟨(_ | _),t⟩ <;> simp only [uncurry_apply_pair,bind_ok]

private theorem draw_then (f : Draw) (g : Op) :
    checked (fun s => do let t ← f s; g t) = (do forced f; checked g) := by
  apply ext
  intro s
  rw [PhysicalTape.bind_run]
  simp only [checked,forced,exec_primitive,Aeneas.Std.bind_assoc]
  apply congrArg (Aeneas.Std.bind (f s))
  funext t
  simp only [bind_ok]

private theorem draw_draw (f g : Draw) :
    forced (fun s => do let t ← f s; g t) = (do forced f; forced g) := by
  apply ext
  intro s
  rw [PhysicalTape.bind_run]
  simp only [forced,exec_primitive,Aeneas.Std.bind_assoc]
  apply congrArg (Aeneas.Std.bind (f s))
  funext t
  simp only [bind_ok]

private def repeatStep (p : Program Unit) : Nat → Program Unit
  | 0 => pure ()
  | n+1 => do p; repeatStep p n

private theorem repeat_many (p : Program Unit) (n : Nat) :
    repeatStep p n = PhysicalTape.many n p := by
  have aux (i k : Nat) : repeatStep p k = (do for _ in List.range' i k do p) := by
    induction k generalizing i with
    | zero => simp only [repeatStep,List.range'_zero,List.forIn_nil,pure_bind]
    | succ k ih =>
      simp only [repeatStep,List.range'_succ,List.forIn_cons,bind_assoc,pure_bind]
      rw [ih (i+1)]
  simpa only [PhysicalTape.many,_root_.Std.Legacy.Range.forIn_eq_forIn_range',
    _root_.Std.Legacy.Range.size,Nat.sub_zero,Nat.add_sub_cancel,Nat.div_one] using aux 0 n

/-- The last unsuccessful scalar can consume a prefix of whole words.
    Keep that updated physical reader in the callback result. -/
def one (s : State) : Result (IntroPlan.Reply State Unit) := do
  if s.ground.isNone then
    let (a,r) ← TapeBufferReader.value s.reader
    ok (a,{s with reader := r})
  else fail .panic

def batch : Nat → Op
  | 0 => fun s => ok (.Ok (),s)
  | n+1 => IntroPlan.thenRead one (batch n)

theorem one_eq : checked one = fresh value := by
  apply ext
  intro s
  simp only [checked,one,fresh,value,exec_primitive]
  split
  · rw [Aeneas.Std.bind_assoc]
    apply congrArg (Aeneas.Std.bind (TapeBufferReader.value s.reader))
    apply funext
    rintro ⟨(_ | _),t⟩ <;> simp only [uncurry_apply_pair,bind_ok]
  · rw [bind_fail]

theorem batch_eq (n : Nat) : checked (batch n) = nextValues n := by
  change _ = PhysicalTape.many n (fresh value)
  rw [← repeat_many]
  induction n with
  | zero =>
    apply ext
    intro s
    simp only [checked,exec_primitive,batch,bind_ok,uncurry_apply_pair,repeatStep]
    rfl
  | succ n ih => rw [batch,checked_then,one_eq,ih,repeatStep]

def adapter : RustIntro.Reader State Unit where
  sample_one s := do
    let o ← execute sample s
    match o with
    | some (_,t) => ok t
    | none => fail .panic
  values s w := batch w.val s

theorem sample_eq : forced adapter.sample_one = discard sample := by
  apply ext
  intro s
  change _ = execute ((fun _ => ()) <$> sample) s
  rw [← bind_pure_comp]
  rw [PhysicalTape.bind_run]
  cases hg : s.ground <;>
    simp only [forced,adapter,sample,exec_primitive,hg,Aeneas.Std.bind_assoc,bind_ok]
  · apply congrArg (Aeneas.Std.bind _)
    apply funext
    rintro ⟨_,_⟩
    simp only [uncurry_apply_pair,bind_ok]
    rfl
  · rfl

theorem values_eq (w : Usize) :
    checked (fun s => adapter.values s w) = nextValues w.val := batch_eq w.val

theorem draws_eq (n : Nat) :
    forced (IntroPlan.draws adapter n) = draws n := by
  change _ = PhysicalTape.many n (discard sample)
  rw [← repeat_many]
  induction n with
  | zero =>
    apply ext
    intro s
    simp only [forced,exec_primitive,IntroPlan.draws,bind_ok,repeatStep]
    rfl
  | succ n ih =>
    rw [show IntroPlan.draws adapter (n+1) = fun s => do
      let t ← adapter.sample_one s
      IntroPlan.draws adapter n t from funext fun s => IntroPlan.draws.eq_2 _ _ _,
      draw_draw, sample_eq,ih,repeatStep]

theorem rounds_eq (n : Nat) (w : Usize) :
    checked (IntroPlan.rounds adapter w n) = PhysicalTape.rounds n w.val := by
  let p : Program Unit := do nextValues w.val; draws 1
  have eq : PhysicalTape.rounds n w.val = PhysicalTape.many n p := by
    simp only [p,PhysicalTape.rounds,PhysicalTape.many,bind_assoc]
  rw [eq,← repeat_many]
  clear eq
  induction n with
  | zero =>
    apply ext
    intro s
    simp only [checked,exec_primitive,IntroPlan.rounds,bind_ok,uncurry_apply_pair,repeatStep]
    rfl
  | succ n ih =>
    have step : IntroPlan.rounds adapter w (n+1) =
        IntroPlan.thenRead (fun s => adapter.values s w) (fun t => do
          let u ← adapter.sample_one t
          IntroPlan.rounds adapter w n u) := funext fun s => IntroPlan.rounds.eq_2 _ _ _ _
    have single : discard sample = draws 1 := by
      change _ = PhysicalTape.many 1 (discard sample)
      rw [← repeat_many,repeatStep,repeatStep]
      simp
    rw [step,checked_then (fun s => adapter.values s w)
      (fun t => do let u ← adapter.sample_one t; IntroPlan.rounds adapter w n u),
      values_eq,draw_then,sample_eq,single,repeatStep]
    simp only [p,bind_assoc,ih]

def play : List IntroPlan.Call → Program Unit
  | [] => pure ()
  | .draw n :: rest => do draws n; play rest
  | .rounds n w :: rest => do PhysicalTape.rounds n w.val; play rest
  | .values w :: rest => do nextValues w.val; play rest

/-- The checked interpreter may be reused for any such script. -/
theorem follow_eq (xs : List IntroPlan.Call) :
    checked (IntroPlan.follow adapter xs) = play xs := by
  induction xs with
  | nil =>
    apply ext
    intro s
    simp only [play,checked,exec_primitive,IntroPlan.follow,bind_ok,uncurry_apply_pair]
    rfl
  | cons a xs ih =>
    change checked (fun s => IntroPlan.follow adapter (a::xs) s) = _
    cases a <;> simp only [IntroPlan.follow,play]
    · rw [draw_then,draws_eq,ih]
    · rw [checked_then,rounds_eq,ih]
    · rw [checked_then,values_eq,ih]

def invoke (log high groups : Usize) : Program Unit :=
  checked (fun s => RustIntro.run adapter s log high groups)

/-- All physical inputs, including truncated tapes and cached challenges.
    The two sides have identical Aeneas effects before any rejection. -/
theorem invoke_eq (g : Shape) (log high groups : Usize)
    (hl : log.val = g.logCalls) (hh : high.val = g.highLog) (hg : groups.val = g.groups)
    (fits : 18 + log.val ≤ Usize.max) :
    invoke log high groups = PhysicalRoute.mainBody g := by
  have script : invoke log high groups = play (IntroPlan.plan log.val high.val groups) := by
    rw [← follow_eq]
    apply congrArg checked
    exact funext fun s => IntroPlan.run_eq adapter s log high groups fits
  rw [script]
  have ret : (do draws 17; pure ()) = draws 17 := by simp
  simp only [IntroPlan.plan,play,hl,hh,hg,PhysicalRoute.mainBody,ret,
    show (2#usize).val = 2 by rfl,show (3#usize).val = 3 by rfl,
    show (32#usize).val = 32 by rfl,show (64#usize).val = 64 by rfl]

def Fits (g : Shape) : Prop :=
  18 + g.logCalls ≤ Usize.max ∧ g.highLog ≤ Usize.max ∧ g.groups ≤ Usize.max

theorem shape_fits (n : Nat) (lo : 1 ≤ n) (hi : n ≤ 1024) : Fits (shape n) := by
  obtain ⟨_,mu,lanes⟩ := TapeOod.shape_bounds n lo hi
  have groups : 3 * (shape n).groups ≤ (shape n).lanes :=
    Nat.le_mul_of_pos_right _ (Nat.two_pow_pos _)
  have cap : 64 ≤ Usize.max := by scalar_tac
  simp only [Fits,shape] at *
  omega

def body (g : Shape) (h : Fits g) : Program Unit :=
  invoke (machine g.logCalls (by unfold fitsWord; exact (Nat.le_add_left ..).trans h.1))
    (machine g.highLog h.2.1) (machine g.groups h.2.2)

theorem body_eq (g : Shape) (h : Fits g) : body g h = PhysicalRoute.mainBody g :=
  invoke_eq g _ _ _ rfl rfl rfl h.1

instance (g : Shape) : Decidable (Fits g) := by
  unfold Fits
  infer_instance

/-- A freestanding entry point for replay after geometry selection.
    Unsupported arithmetic is an execution fault. No alternate route
    handles an ill-sized conversion. -/
def guarded (g : Shape) : Program Unit :=
  if h : Fits g then body g h else primitive (fun _ => fail .panic)

theorem guarded_of_fits (g : Shape) (h : Fits g) :
    guarded g = PhysicalRoute.mainBody g := by
  rw [guarded,dite_eq_left h,body_eq]

theorem guarded_eq (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024) :
    guarded (shape k) = PhysicalRoute.mainBody (shape k) :=
  guarded_of_fits _ (shape_fits k lo hi)

def route (g : Shape) : Program Unit := do
  let root ← block g.mu
  guarded g
  PhysicalRoute.phases (levels g) root

theorem route_eq (g : Shape) (h : Fits g) : route g = PhysicalRoute.route g := by
  simp only [route,PhysicalRoute.route,guarded_of_fits g h]

theorem route_exact (n : Nat) (lo : 1 ≤ n) (hi : n ≤ 1024) :
    Clean (route (shape n)) (schedule (shape n)) := by
  rw [route_eq _ (shape_fits n lo hi)]
  exact PhysicalRoute.route_exact _ (TapeOod.shape_bounds n lo hi).2.1

end Compact.Portable.IntroRoute
