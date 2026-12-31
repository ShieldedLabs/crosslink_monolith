module
import all Init.Control.State
import all Init.Control.Option
import all TapeSchedule
import all TapeOod
public import TapeBufferReader

/-!
All front observations and challenges use the translated Rust buffer.
The verifier keeps the independent schedule and back-cursor operations.
A normal protocol rejection is distinct from a failed Rust execution.
-/
@[expose] public section
namespace Compact.Portable.PhysicalTape
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatProtocol TapeBuffer
set_option maxHeartbeats 600000

structure State where
  reader : TapeBufferReader.Reader
  back : Slice U8
  ground : Option Scalar

def view (t : State) (s : Sponge) : Cursor :=
  ⟨bytes t.reader.tail,(bytes t.back).reverse,s,t.reader.events,t.ground⟩

abbrev Program := StateT State (OptionT Result)

def execute {α : Type} (p : Program α) (t : State) := (p.run t).run

def primitive {α : Type} (f : State → Result (Option (α × State))) : Program α :=
  fun t => OptionT.mk (f t)

def Related {α : Type} (r : Option (α × State)) (q : Option (α × Cursor)) : Prop :=
  match r with
  | none => q = none
  | some (x,t) => ∃ s, Represents t.reader.buffer s ∧ q = some (x,view t s)

def Sim {α : Type} (p : Program α) (q : Walk α) : Prop :=
  ∀ t s, Represents t.reader.buffer s →
    execute p t ⦃ r => Related r (q.run (view t s)) ⦄

def Clean {α : Type} (p : Program α) (q : Walk α) : Prop :=
  ∀ t s, Represents t.reader.buffer s → t.ground = none →
    execute p t ⦃ r => Related r (q.run (view t s)) ⦄

def KeepsClean {α : Type} (q : Walk α) : Prop :=
  ∀ c x d, q.run c = some (x,d) → c.ground = none → d.ground = none

private theorem bind_run {α β : Type} (p : Program α) (k : α → Program β) (t : State) :
    execute (p >>= k) t = (do
      let o ← execute p t
      match o with
      | some (x,u) => execute (k x) u
      | none => ok none) := by
  apply congrArg (Aeneas.Std.bind (execute p t))
  funext r
  rcases r with _ | ⟨x,u⟩ <;> rfl

theorem constant {α : Type} (x : α) : Sim (pure x) (pure x) := by
  intro t s rep
  change ok (some (x,t)) ⦃ r => Related r (some (x,view t s)) ⦄
  rw [spec_ok]
  exact ⟨s,rep,rfl⟩

theorem both {α β : Type} {p : Program α} {q : Walk α}
    {f : α → Program β} {g : α → Walk β}
    (a : Sim p q) (b : ∀ x, Sim (f x) (g x)) : Sim (p >>= f) (q >>= g) := by
  intro t s rep
  rw [bind_run]
  apply spec_bind (a t s rep)
  rintro (_ | ⟨x,u⟩) h
  · change q.run (view t s) = none at h
    simp [Related,h]
  obtain ⟨z,ready,eq⟩ := h
  simp only [StateT.run_bind, eq]
  exact b x u z ready

theorem conditional {α β : Type} {p : Program α} {q : Walk α}
    {f : α → Program β} {g : α → Walk β}
    (a : Clean p q) (keep : KeepsClean q) (b : ∀ x, Clean (f x) (g x)) :
    Clean (p >>= f) (q >>= g) := by
  intro t s rep clear
  rw [bind_run]
  apply spec_bind (a t s rep clear)
  rintro (_ | ⟨x,u⟩) h
  · change q.run (view t s) = none at h
    simp [Related,h]
  obtain ⟨z,ready,eq⟩ := h
  simp only [StateT.run_bind, eq]
  exact b x u z ready (keep _ _ _ eq clear)

theorem Sim.clean {α : Type} {p : Program α} {q : Walk α} (h : Sim p q) : Clean p q :=
  fun t s rep _ => h t s rep



theorem sim_loop {α β : Type} {xs : List α} {init : β}
    {p : α → β → Program (ForInStep β)} {q : α → β → Walk (ForInStep β)}
    (step : ∀ a b, Sim (p a b) (q a b)) : Sim (forIn xs init p) (forIn xs init q) := by
  induction xs generalizing init with
  | nil =>
    rw [List.forIn_nil,List.forIn_nil]
    exact constant _
  | cons x xs ih =>
    rw [List.forIn_cons,List.forIn_cons]
    refine both (step x init) ?_
    rintro (_ | b)
    · exact constant _
    · exact ih

private theorem failed {α : Type} (c : Cursor) :
    (failure : Walk α).run c = none := by rfl

private theorem reject {α : Type} (t : State) :
    execute (failure : Program α) t = ok none := by rfl

theorem sim_guard (p : Prop) [Decidable p] : Sim (guard p) (guard p) := by
  by_cases h : p
  · simp only [guard,h,ite_true]
    exact constant _
  · intro t s rep
    simp [guard,h,reject,failed,Related]


@[simp] theorem exec_primitive {α} (f : State → Result (Option (α × State))) (t : State) :
    execute (primitive f) t = f t := rfl

/-- A cached challenge from a successful nonce check is returned once.
    Otherwise the challenge and replacement chain come from one squeeze. -/
def sample : Program Scalar := primitive fun t => do
  match t.ground with
  | some x =>
    let r := {t.reader with events := .challenge x :: t.reader.events}
    ok (some (x,{t with reader := r, ground := none}))
  | none =>
    let (raw,b) ← RustRoster.tape_squeeze portable t.reader.buffer
    let x := (mix (rootBytes raw)).1
    let r := {t.reader with buffer := b, events := .challenge x :: t.reader.events}
    ok (some (x,{t with reader := r}))

theorem sample_exact : Sim sample challenge := by
  intro t s rep
  rw [sample,exec_primitive]
  cases ground : t.ground with
  | some x =>
    rw [spec_ok]
    refine ⟨s,rep,?_⟩
    simp [challenge,view,ground]
  | none =>
    apply spec_bind (squeeze_portable _ _ rep)
    rintro ⟨raw,b⟩ ⟨eq,ready⟩
    apply (spec_ok _).mpr
    change mix (rootBytes raw) = _ at eq
    refine ⟨_,ready,?_⟩
    simp [challenge,view,ground,eq]

def value : Program Unit := primitive fun t => do
  let (ans,r) ← TapeBufferReader.value t.reader
  match ans with
  | .Err _ => ok none
  | .Ok () => ok (some ((),{t with reader := r}))

theorem value_exact : Sim value readScalar := by
  intro t s rep
  obtain ⟨x,r,z,first,mirrored,ready⟩ := TapeBufferReader.value_aligned _ _ rep
  let a := TapeBufferReader.mirror t.reader s
  let b := TapeBufferReader.mirror r z
  change TapeOod.value a = ok (x,b) at mirrored
  rw [value,exec_primitive]
  simp only [first,bind_ok]
  by_cases enough : 24 ≤ (bytes t.reader.tail).length
  · have h := TapeOod.value_full a enough
    rw [mirrored,spec_ok] at h
    obtain ⟨eq,eq'⟩ := h
    change x = _ at eq
    subst x
    apply (spec_ok _).mpr
    refine ⟨z,ready,?_⟩
    have out : view {t with reader := r} z = TapeOod.valueState (view t s) :=
      congrArg (fun c : Cursor => {c with back := (bytes t.back).reverse,ground := t.ground}) eq'
    rw [out]
    simp [readScalar,takeFront,guard,view,TapeOod.valueState,enough,-bytes_length]
  · have h := TapeOod.value_short a (show (bytes t.reader.tail).length < 24 by omega)
    rw [mirrored,spec_ok] at h
    have eq : x = .Err () := h.1
    subst x
    simp [Related,readScalar,takeFront,guard,view,enough,failed,-bytes_length]


/-- Model the native assertion before observations. A stale cache must
    never become an ordinary rejection or be silently overwritten. -/
def fresh {α} (p : Program α) : Program α := primitive fun t =>
  if t.ground.isNone then execute p t else fail .panic

theorem checked {α} {p : Program α} {q : Walk α} (h : Clean p q) :
    Clean (fresh p) q := by
  intro t s rep clear
  rw [fresh,exec_primitive,ite_eq_left (by simp [clear])]
  exact h _ _ rep clear

/-- A single translated controller consumes the commitment, all draws
    and one value from the front region. No back bytes are offered. -/
def block (n : Nat) : Program Bytes := fresh <| primitive fun t => do
  if hn : n ≤ Usize.max then
    let (ans,r) ← RustRoster.read_ood TapeBufferReader.adapter t.reader (machine n hn)
    match ans with
    | .Err _ => ok none
    | .Ok d => ok (some (bytes d.to_slice,{t with reader := r}))
  else fail .panic

private def restore (back : Bytes) (c : Cursor) : Cursor := {c with back := back}

private theorem draws_restore (b : Bytes) (c : Cursor) (n : Nat) :
    TapeOod.draws n (restore b c) = restore b (TapeOod.draws n c) := by
  induction n generalizing c with
  | zero => rfl
  | succ i ih =>
    rw [TapeOod.draws,TapeOod.draws]
    exact ih (TapeOod.advance c)

private theorem opening_restore (b : Bytes) (c : Cursor) (n : Nat) :
    (TapeOod.opening n).run (restore b c) =
      ((TapeOod.opening n).run c).map (fun x => (x.1,restore b x.2)) := by
  rw [TapeOod.opening_run,TapeOod.opening_run]
  simp only [show (restore b c).front = c.front by rfl]
  split
  · rw [show TapeOod.rootState (restore b c) = restore b (TapeOod.rootState c) by rfl,
      draws_restore]
    rfl
  · rfl


private theorem complete_block (n : Nat) (c : Cursor) :
    (TapeOod.frontier n c).1.map (fun d => (d,(TapeOod.frontier n c).2)) =
      (TapeOod.opening n).run c := by
  rw [TapeOod.opening_run]
  unfold TapeOod.frontier
  simp only [(TapeOod.draws_shape ..).1,
    show (TapeOod.rootState c).front = c.front.drop 32 by rfl,List.length_drop]
  split_ifs <;> first | rfl | omega

theorem block_exact (n : Nat) (bound : n ≤ 30) : Clean (block n) (TapeOod.opening n) := by
  have hn : n ≤ Usize.max := by scalar_tac
  apply checked
  intro t s rep clear
  let a := (TapeBufferReader.mirror t.reader s).view
  have window : view t s = restore (bytes t.back).reverse a := by
    simp [a,restore,view,TapeOod.Reader.view,TapeBufferReader.mirror,clear]
  rw [exec_primitive,dite_eq_left hn,window,opening_restore]
  apply spec_bind (TapeBufferReader.exact_read _ _ rep (machine n hn))
  rintro ⟨x,r⟩ ⟨z,ready,h⟩
  change TapeOod.answer (x,TapeBufferReader.mirror r z) = TapeOod.frontier n a at h
  rw [← complete_block,← h]
  cases x with
  | Err => simp [Related,TapeOod.answer]
  | Ok d =>
    apply (spec_ok _).mpr
    refine ⟨z,ready,?_⟩
    simp [TapeOod.answer,TapeBufferReader.mirror,TapeOod.Reader.view,view,restore,clear]

def nextValues (n : Nat) : Program Unit := do
  for _ in [:n] do fresh value

def draws (n : Nat) : Program Unit := do
  for _ in [:n] do discard sample

def rounds (n width : Nat) : Program Unit := do
  for _ in [:n] do
    nextValues width
    draws 1

theorem draws_exact (n : Nat) : Sim (draws n) (draw n) := by
  unfold draws draw
  simp only [_root_.Std.Legacy.Range.forIn_eq_forIn_range']
  have step : Sim (discard sample) (discard challenge) :=
    both sample_exact (fun _ => constant ())
  exact both (sim_loop (fun _ _ => both step (fun _ => constant _))) (fun _ => constant _)


private theorem keeps {α : Type} {n : Nat} {q : Walk α}
    (h : TapeSchedule.Progress n q) : KeepsClean q :=
  fun c x d run => (h c x d run).2.2

private def many (n : Nat) (p : Program Unit) : Program Unit := do
  for _ in [:n] do p

private theorem repeat_clean {p : Program Unit} {q : Walk Unit}
    (h : Clean p q) (pres : KeepsClean q) (n : Nat) :
    Clean (many n p) (TapeSchedule.repeatWalk n q) := by
  have list (i cnt : Nat) : Clean (do for _ in List.range' i cnt do p)
      (do for _ in List.range' i cnt do q) := by
    induction cnt generalizing i with
    | zero =>
      simp only [List.range'_zero,List.forIn_nil,pure_bind]
      exact (constant _).clean
    | succ n ih =>
      simp only [List.range'_succ,List.forIn_cons,bind_assoc,pure_bind]
      exact conditional h pres (fun _ => ih (i+1))
  simpa only [many,TapeSchedule.repeatWalk,_root_.Std.Legacy.Range.forIn_eq_forIn_range',
    _root_.Std.Legacy.Range.size,Nat.sub_zero,Nat.add_sub_cancel,Nat.div_one] using list 0 n

theorem values_exact (n : Nat) : Clean (nextValues n) (readScalars n) :=
  repeat_clean (checked value_exact.clean) (keeps TapeSchedule.scalar_step) n

theorem rounds_exact (n w : Nat) : Clean (rounds n w) (FlatProtocol.rounds n w) := by
  have one := conditional (values_exact w) (keeps (TapeSchedule.scalars_step w))
    (fun _ => (draws_exact 1).clean)
  have pres := keeps (TapeSchedule.bind_step (TapeSchedule.scalars_step w)
    (g := fun _ => draw 1) (fun _ => TapeSchedule.draw_step 1))
  simpa only [many,rounds,FlatProtocol.rounds,TapeSchedule.repeatWalk,bind_assoc,pure_bind]
    using repeat_clean one pres n

end Compact.Portable.PhysicalTape
