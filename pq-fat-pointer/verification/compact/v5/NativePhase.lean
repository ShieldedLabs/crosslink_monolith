module
import all Init.Control.State
import all Init.Control.Option
import all TapeSchedule
public import NativeHandoff

/-!
Compose the actual translated front operations and phase. Authentication
of exactly the supplied rows is the remaining callback contract. The
controller does not authenticate a row or evaluate a proof equation.
-/
@[expose] public section
namespace Compact.Portable.NativePhase
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol ReaderNonce ReaderTranscript RustNonce NativeHandoff PhasePlan
set_option maxHeartbeats 1200000
set_option maxRecDepth 1900

variable {E A B X Y : Type}

structure At (tail : Bytes) (left : Nat) (t : T) (c : Cursor) : Prop where
  state : FrontReader.State t c
  ready : TapeSchedule.Ready left c
  checked : t.checked = true
  limit : c.front.length ≤ left
  capacity : t.read.openings.val.length + left / 24 ≤ Usize.max
  paths : left ≤ c.front.length → ReadStore.Paths tail t c

theorem At.move {tail : Bytes} {n left : Nat} {t u : T} {c d : Cursor}
    (a : At tail (n+left) t c) (move : ReadStore.Move c d) (s : FrontReader.State u d)
    (same : FrontReader.Kept t u) (q : TapeSchedule.Ready left d)
    (size : d.front.length + n = c.front.length) : At tail left u d := by
  refine ⟨s,q,same.mode.trans a.checked,?_,?_,?_⟩
  · have lim := a.limit
    omega
  · rw [same.openings]
    have cap := a.capacity
    omega
  · intro enough
    exact move.keep a.state.window s.window
      (congrArg (fun xs => xs.val.map ReadStore.opening) same.openings.symm) (a.paths (by omega))

/-- A single-slice back read may cross the split on a truncated input.
    If the reference already failed, native success must leave less than
    the mandatory remaining front budget. Every success propagates any
    earlier shortage. At budget zero, neither discrepancy can survive. -/
def Exit (tail : Bytes) (left : Nat) (short : Prop) (encode : A → X)
    (want : Option (X × Cursor)) (out : core.result.Result A E × T) : Prop :=
  match out.1 with
  | .Err _ => want = none
  | .Ok a => ∃ d, At tail left out.2 d ∧
      (want = some (encode a,d) ∨ want = none ∧ d.front.length < left) ∧
      (short → d.front.length < left)

def Check (tail : Bytes) (cost : Nat) (encode : A → X)
    (op : Op T E A) (walk : Walk X) : Prop :=
  ∀ t c left, At tail (cost+left) t c →
    op t ⦃ out => Exit tail left (c.front.length < cost+left) encode (walk.run c) out ⦄

theorem Check.seq {tail : Bytes} {n m : Nat} {f : Op T E A} {g : A → Op T E B}
    {read : Walk X} {next : X → Walk Y} {encode : A → X} {pack : B → Y}
    (a : Check tail n encode f read)
    (b : ∀ x, Check tail m pack (g x) (next (encode x))) :
    Check tail (n+m) pack (chain f g) (read >>= next) := by
  intro t c left s
  rw [Nat.add_assoc] at s ⊢
  obtain ⟨⟨r,u⟩,eq,post⟩ := found (a t c (m+left) s)
  rw [chain,eq,bind_ok,uncurry_apply_pair]
  cases r with
  | Err e =>
    change read.run c = none at post
    simp [spec_ok,Exit,post]
  | Ok x =>
    obtain ⟨d,state,step,short⟩ := post
    obtain ⟨⟨z,v⟩,run,post'⟩ := found (b x u d left state)
    dsimp only
    rw [run,spec_ok]
    cases z with
    | Err e =>
      change (next (encode x)).run d = none at post'
      rcases step with eq | ⟨eq,_⟩ <;> simp [Exit,eq,post']
    | Ok z =>
      obtain ⟨after,finish,agree,deficit⟩ := post'
      refine ⟨after,finish,?_,deficit ∘ short⟩
      rcases step with eq | ⟨eq,tooShort⟩
      · simpa [eq] using agree
      · exact .inr ⟨by simp [eq],deficit tooShort⟩

theorem pure_step (tail : Bytes) (encode : A → X) (x : A) :
    Check tail 0 encode (ret (E := E) x) (pure (encode x)) := by
  intro t c left a
  rw [ret,spec_ok]
  exact ⟨c,by simpa using a,.inl rfl,by simp⟩

theorem front {cost : Nat} {op : FrontReader.Op} {w : Walk Unit}
    (tail : Bytes) (err : TranscriptVerifierError → E) (proof : FrontReader.Law cost op w)
    (step : ReadStore.Front w)
    (size : ∀ c d, w.run c = some ((),d) → d.front.length + cost = c.front.length) :
    Check tail cost id (fun t => carry err (op t)) w := by
  intro t c left s
  obtain ⟨⟨r,u⟩,run,post⟩ := found (proof t c left s.state s.ready)
  simp only [carry,run,bind_ok,uncurry_apply_pair]
  cases r with
  | Err e => rw [spec_ok]; exact post.2
  | Ok x =>
    obtain ⟨d,eq,next,same,room⟩ := post
    rw [spec_ok]
    have used := size c d eq
    exact ⟨d,s.move (step c () d eq) next same room used,.inl eq,by omega⟩

theorem rounds (h : Hooks E) (tail : Bytes) (n : Usize) :
    Check tail (48*n.val) id (fun t => (reader h).rounds t n 2#usize)
      (FlatProtocol.rounds n.val 2) := by
  have fixed : (fun t => (reader h).rounds t n 2#usize) =
      fun t => carry h.error (IntroPlan.rounds FrontReader.introReader 2#usize n.val t) := by
    funext t
    simp only [reader,IntroPlan.rounds_eq]
  rw [fixed]
  exact front tail h.error (FrontReader.rounds n.val 2#usize) (ReadStore.batches _ _)
    (fun c d eq => (TapeSchedule.rounds_step n.val 2 c () d eq).1)

theorem values (h : Hooks E) (tail : Bytes) (n : Usize) :
    Check tail (24*n.val) id (fun t => (reader h).values t n) (readScalars n.val) :=
  front tail h.error (FrontReader.batch n) (ReadStore.values _)
    (fun c d eq => (TapeSchedule.scalars_step n.val c () d eq).1)

def digest (r : Root) : Bytes := bytes r.to_slice

theorem block (h : Hooks E) (tail : Bytes) (n : Usize) :
    Check tail 56 digest (fun t => (reader h).block t n) (TapeOod.opening n.val) := by
  intro t c left s
  obtain ⟨⟨r,u⟩,run,post⟩ :=
    found (FrontReader.read t c s.state (s.ready.weaken (Nat.le_add_right ..)) n)
  have a := post.exact
  simp only [reader,carry,run,bind_ok,uncurry_apply_pair]
  cases r with
  | Err e => rw [spec_ok]; exact a
  | Ok x =>
    obtain ⟨d,eq,next,same⟩ := a
    rw [spec_ok]
    have size := (TapeSchedule.opening_step n.val c _ d eq).1
    exact ⟨d,s.move (ReadStore.front_opening n.val c _ d eq) next same
      (TapeSchedule.proceed (TapeSchedule.opening_step _) s.ready eq) size,.inl eq,by omega⟩

/-- Local, still open, Merkle obligation. It is restricted to inputs
    actually supplied by the validated prefix, including repeated positions.
    No assumptions about honest proofs, hash behavior, or arithmetic are
    added to the controller. -/
def OpenRows (h : Hooks E) (tail : Bytes) (v : FlatProtocol.Level) : Prop :=
  ∀ (root : Root) (d w p : Usize), d.val = v.depth → w.val = v.words →
    p.val = (if v.folds == 6 then 64 else v.words) →
    ∀ (left : Nat) (t : T) (c : Cursor) (qs : PositionLoop.Buffer),
      At tail left t c → t.sponge.ground = none →
      t.read.openings.val.length + left / 24 + 1 ≤ Usize.max →
      qs.val.length = v.count → (∀ i ∈ PositionLoop.indices qs, i < 2^v.depth) →
      h.«open» t root d qs w p ⦃ out =>
        Exit tail left (c.front.length < left) id ((openRows v (digest root) (v.folds == 6)
          (PositionLoop.indices qs)).run c) out ⦄

def authenticate (v : FlatProtocol.Level) (root : Bytes) : Walk Unit := do
  let qs ← prepare v
  openRows v root (v.folds == 6) qs

theorem opening (h : Hooks E) (g : Shape) (small : g.mu ≤ 30)
    (v : FlatProtocol.Level) (member : v ∈ levels g) (tail : Bytes)
    (rows : OpenRows h tail v) (root : Root) (d n w p : Usize)
    (hd : d.val = v.depth) (hn : n.val = v.count) (hw : w.val = v.words)
    (hp : p.val = (if v.folds == 6 then 64 else v.words)) :
    Check tail 24 id (PhasePlan.opening (reader h) root d n w p v.final)
      (authenticate v (digest root)) := by
  intro t c left a
  rw [← PhasePlan.opening_eq]
  rcases reduce h g small v member d n hd hn w p root t c left a.state a.ready a.checked with
    ⟨e,u,_,stop,eq⟩ | ⟨qs,u,z,pre,eq⟩
  · rw [eq,spec_ok]
    simp [Exit,authenticate,stop]
  · have paid : z.front.length + 24 = c.front.length := by
      rw [pre.front,List.length_drop]
      cases grindEq : grind.run c with
      | none => have run := pre.run; simp [prepare,grindEq] at run
      | some pair =>
        obtain ⟨_,b⟩ := pair
        have enough := (FrontReader.grind_bytes grindEq).2.2
        omega
    have account := a.move pre.move pre.state pre.kept pre.ready paid
    have cap : u.read.openings.val.length + left / 24 + 1 ≤ Usize.max := by
      rw [pre.kept.openings]
      have bound := a.capacity
      omega
    rw [eq,show (c.front.length < 24+left) = (z.front.length < left) by apply propext; omega]
    simpa [authenticate,pre.run] using
      rows root d w p hd hw hp left u z qs account pre.clear cap pre.size pre.range

theorem Check.andThen {tail : Bytes} {n m : Nat} {f : Op T E Unit} {g : Op T E B}
    {read : Walk Unit} {next : Walk Y} {pack : B → Y}
    (a : Check tail n id f read) (b : Check tail m pack g next) :
    Check tail (n+m) pack (chain f (fun _ => g)) (read >>= fun _ => next) :=
  a.seq (next := fun _ => next) (fun _ => b)

def cost (v : FlatProtocol.Level) : Nat :=
  48*v.folds + (if v.final then 24*2^v.remaining + (24 + (48*v.remaining + 0)) else 56 + (24 + 0))

def step (v : FlatProtocol.Level) (root : Bytes) : Walk (Option Bytes) := do
  FlatProtocol.rounds v.folds 2
  if v.final then
    readScalars (2^v.remaining)
    authenticate v root
    FlatProtocol.rounds v.remaining 2
    pure none
  else
    let next ← TapeOod.opening v.remaining
    authenticate v root
    pure (some next)

/-- Full translated phase assuming only the still-open Merkle interface.
    The next root is the root read before grinding. The current root,
    never the next one, authenticates the sampled rows. -/
theorem run (h : Hooks E) (g : Shape) (small : g.mu ≤ 30)
    (v : FlatProtocol.Level) (member : v ∈ levels g) (tail : Bytes)
    (rows : OpenRows h tail v) (root : Root) (data : RustLevel.Schedule) (n : Usize)
    (agree : PhasePlan.Matches v data n) :
    Check tail (cost v) (Option.map digest) (fun t => RustPhase.run (reader h) t root data n)
      (step v (digest root)) := by
  obtain ⟨f,m,d,w,p,last⟩ := data
  obtain ⟨hf,hm,hd,hn,hw,hp,hl,shift⟩ := agree
  subst last
  have start := rounds h tail f
  rw [hf] at start
  have auth := opening h g small v member tail rows root d n w p hd hn hw hp
  simp only [PhasePlan.run_eq,PhasePlan.phase,step,cost]
  cases final : v.final with
  | true =>
    obtain ⟨z,eq,size⟩ := found (shift final).2
    have read := values h tail z
    have done := rounds h tail m
    rw [size] at read
    rw [hm] at done
    rw [final] at auth
    simp only [ite_true,eq,bind_ok]
    exact start.andThen (read.andThen (auth.andThen (done.andThen
      (pure_step tail (Option.map digest) (none : Option Root)))))
  | false =>
    have read := block h tail m
    rw [hm] at read
    rw [final] at auth
    simp only [Bool.false_eq_true,ite_false]
    apply start.andThen
    apply read.seq
    intro next
    exact auth.andThen (pure_step tail (Option.map digest) (some next))

end Compact.Portable.NativePhase
