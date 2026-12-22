module
import all Init.Control.State
public import TapeOod

/-!
The v5 transcript has a fixed front budget but adaptively opens paths
from the back. Check the state needed for *every* commitment and
out-of-domain evaluation, including all nonfinal WHIR levels.

Only these openings run the extracted controller and byte decoders.
The sponge, other operations and schedule are the independent reference.
-/

@[expose] public section
namespace Compact.Portable.TapeSchedule
open Aeneas Aeneas.Std Aeneas.Std.WP RustPilot
open FlatSpec FlatProtocol TapeOod

set_option maxHeartbeats 240000

/-- Enough front bytes for the remaining schedule, or no back region
    (including proofs truncated inside the front region). -/
structure Ready (remaining : Nat) (c : Cursor) : Prop where
  budget : remaining ≤ c.front.length ∨ c.back = []
  fits : c.front.length + c.back.length ≤ Usize.max
  clean : c.ground = none

theorem Ready.weaken {a b : Nat} {c : Cursor} (h : Ready a c) (small : b ≤ a) :
    Ready b c :=
  ⟨h.budget.imp_left (Nat.le_trans small), h.fits, h.clean⟩

theorem fresh_ready (g : Shape) (seed : Bytes) (p : Slice U8) :
    Ready (frontBytes g) (initial g seed (bytes p)) := by
  constructor
  · by_cases fits : frontBytes g ≤ (bytes p).length
    · left
      simpa [initial] using fits
    · right
      simp [initial, List.drop_eq_nil_of_le (by omega : (bytes p).length ≤ frontBytes g)]
  · have h := p.property
    simp only [initial, List.length_take, List.length_reverse, List.length_drop, bytes_length]
    omega
  · rfl

/-- The outer option reports successful execution of the extracted
    controller. The inner option distinguishes rejection and success. -/
def observe (c : Cursor) (r : Result (Reply TapeDigest.Digest)) :
    Option (Option (Bytes × Cursor)) :=
  match r.match with
  | .ok out => some ((outcome out).map fun r => (r.1, separate (c.front.length-56) r.2))
  | .vis .. | .div => none

def checked (n : Nat) (c : Cursor) : Option (Option (Bytes × Cursor)) :=
  if hn : n ≤ Usize.max then
    let all := c.front ++ c.back.reverse
    if hp : all.length ≤ Usize.max then
      let s : TapeOod.Reader := ⟨packedSlice all hp, c.sponge, c.events⟩
      observe c (RustRoster.read_ood adapter s (machine n hn))
    else none
  else none

private theorem observe_of (c : Cursor) (r : Result (Reply TapeDigest.Digest))
    (expected : Option (Bytes × Cursor)) (h : r ⦃ out =>
      (outcome out).map (fun x => (x.1, separate (c.front.length-56) x.2)) = expected ⦄) :
    observe c r = some expected := by
  cases r using Result.cases with
  | ret x => simp [observe, (spec_ok x).mp h]
  | vis e cont => simp at h
  | div => simp at h

theorem checked_eq (n : Nat) (c : Cursor) (bound : n ≤ 30) (ok : Ready 56 c) :
    checked n c = some ((opening n).run c) := by
  have hn : n ≤ Usize.max := by scalar_tac
  have hp : (c.front ++ c.back.reverse).length ≤ Usize.max := by
    simpa using ok.fits
  let s : TapeOod.Reader := ⟨packedSlice _ hp, c.sponge, c.events⟩
  have window : s.view = joined c := by
    simp [s, TapeOod.Reader.view, packed_eq, joined, ok.clean]
  have h := TapeOod.resume s (machine n hn) c window ok.budget
  unfold checked
  rw [dite_eq_left hn]
  dsimp only
  rw [dite_eq_left hp]
  change observe c (RustRoster.read_ood adapter s (machine n hn)) = _
  exact observe_of _ _ _ h

def translated (n : Nat) : Walk Bytes := fun c => (checked n c).join

/-- Local equivalence is needed only at states actually scheduled.
    The concrete instance proves normal execution separately in checked_eq. -/
def OpeningLaw (read : Nat → Walk Bytes) : Prop :=
  ∀ n c, n ≤ 30 → Ready 56 c → (read n).run c = (opening n).run c

theorem translated_law : OpeningLaw translated := by
  intro n c bound ready
  change (checked n c).join = _
  rw [checked_eq n c bound ready]
  rfl

private def Progress {α : Type} (n : Nat) (op : Walk α) : Prop :=
  ∀ (c : Cursor) (a : α) (d : Cursor), op.run c = some (a,d) →
    d.front.length + n = c.front.length ∧ d.back.length ≤ c.back.length ∧
    (c.ground = none → d.ground = none)

private theorem proceed {α : Type} {m left : Nat} {op : Walk α} {c d : Cursor} {a : α}
    (step : Progress m op) (enter : Ready (m+left) c)
    (run : op.run c = some (a,d)) : Ready left d := by
  obtain ⟨size,back,clean⟩ := step c a d run
  obtain ⟨budget,fits,ground⟩ := enter
  exact ⟨by rcases budget with h|h
            · left; omega
            · right; rw [h] at back; simpa using back,
         by omega, clean ground⟩

private theorem unchanged {α : Type} (x : α) : Progress 0 (pure x) := by
  intro c a d h
  simp at h
  obtain ⟨rfl,rfl⟩ := h
  simp

private theorem bind_step {α β : Type} {n m : Nat} {f : Walk α} {g : α → Walk β}
    (left : Progress n f) (right : ∀ a, Progress m (g a)) : Progress (n+m) (f >>= g) := by
  intro c b e run
  cases h : f.run c with
  | none => simp [h] at run
  | some p =>
    obtain ⟨a,d⟩ := p
    simp [h] at run
    obtain ⟨size,back,clean⟩ := left c a d h
    obtain ⟨size',back',clean'⟩ := right a d b e run
    exact ⟨by omega, by omega, clean' ∘ clean⟩

private theorem draws_clean (i : Nat) (c : Cursor) (h : c.ground = none) :
    (draws i c).ground = none := by
  induction i generalizing c with
  | zero => exact h
  | succ i ih => exact ih (advance c) rfl

private theorem opening_step (n : Nat) : Progress 56 (opening n) := by
  intro c a d h
  rw [opening_run] at h
  split at h
  · simp only [Option.some.injEq, Prod.mk.injEq] at h
    rw [← h.2]
    refine ⟨?_,?_,draws_clean n (rootState c)⟩
    · simp only [valueState, (draws_shape ..).1, rootState, List.length_drop]
      omega
    · rw [show (valueState _).back = (draws n (rootState c)).back by rfl, (draws_shape ..).2.1]
      exact le_rfl
  · contradiction

private theorem draw_step (n : Nat) : Progress 0 (draw n) := by
  intro c a d h
  rw [draw_run] at h
  simp only [Option.some.injEq, Prod.mk.injEq] at h
  rw [← h.2, (draws_shape ..).1, (draws_shape ..).2.1]
  exact ⟨rfl, le_rfl, draws_clean n c⟩

private theorem failure_run (c : Cursor) : (failure : Walk Unit).run c = none := rfl

private theorem scalar_step : Progress 24 readScalar := by
  intro c a d h
  by_cases fits : 24 ≤ c.front.length
  · simp [readScalar, takeFront, guard, fits] at h
    subst d
    simp
    omega
  · simp [readScalar, takeFront, guard, fits, failure_run] at h

private def repeatWalk (n : Nat) (op : Walk Unit) : Walk Unit := do
  for _ in [:n] do op

private theorem repeat_step {cost : Nat} {op : Walk Unit} (step : Progress cost op) (n : Nat) :
    Progress (cost*n) (repeatWalk n op) := by
  have list (i count : Nat) : Progress (cost*count) (do
      for _ in List.range' i count do op) := by
    induction count generalizing i with
    | zero =>
      simp only [Nat.mul_zero, List.range'_zero, List.forIn_nil, pure_bind]
      exact unchanged ()
    | succ n ih =>
      simp only [List.range'_succ, List.forIn_cons, bind_assoc, pure_bind]
      rw [Nat.mul_succ, Nat.add_comm]
      exact bind_step step (fun _ => ih (i+1))
  simpa only [repeatWalk, _root_.Std.Legacy.Range.forIn_eq_forIn_range',
    _root_.Std.Legacy.Range.size, Nat.sub_zero, Nat.add_sub_cancel, Nat.div_one] using list 0 n

private theorem scalars_step (n : Nat) : Progress (24*n) (readScalars n) :=
  repeat_step scalar_step n

private theorem rounds_step (n w : Nat) : Progress (24*w*n) (rounds n w) := by
  simpa only [rounds, repeatWalk, bind_assoc, pure_bind, Nat.add_zero] using
    repeat_step (bind_step (scalars_step w) (fun _ => draw_step 1)) n

private theorem zero_bind {α β : Type} {f : Walk α} {g : α → Walk β}
    (left : Progress 0 f) (right : ∀ a, Progress 0 (g a)) : Progress 0 (f >>= g) :=
  bind_step left right

private theorem zero_loop {α β : Type} {xs : List α} {s : β}
    {f : α → β → Walk (ForInStep β)} (step : ∀ a x, Progress 0 (f a x)) :
    Progress 0 (forIn xs s f) := by
  induction xs generalizing s with
  | nil =>
    rw [List.forIn_nil]
    exact unchanged _
  | cons x xs ih =>
    rw [List.forIn_cons]
    refine zero_bind (step x s) ?_
    rintro (_ | s)
    · exact unchanged _
    · exact ih

private theorem zero_map {α β : Type} {xs : List α} {f : α → Walk β}
    (step : ∀ a, Progress 0 (f a)) : Progress 0 (xs.mapM f) := by
  induction xs with
  | nil =>
    rw [List.mapM_nil]
    exact unchanged _
  | cons a xs ih =>
    rw [List.mapM_cons]
    exact zero_bind (step a) (fun _ => zero_bind ih (fun _ => unchanged _))

private theorem zero_guard (p : Prop) [Decidable p] :
    Progress 0 (guard p) := by
  intro c a d h
  by_cases pos : p <;> simp [guard,pos,failure_run] at h
  subst d
  simp

private theorem zero_challenge : Progress 0 challenge := by
  intro c a d h
  simp [challenge] at h
  obtain ⟨_,rfl⟩ := h
  simp

private theorem zero_back (n : Nat) : Progress 0 (takeBack n) := by
  intro c a d h
  by_cases fits : n ≤ c.back.length <;> simp [takeBack,guard,fits,failure_run] at h
  obtain ⟨_,rfl⟩ := h
  simp

private theorem zero_lift {α : Type} (x : Option α) :
    Progress 0 (liftM x) := by
  intro c a d h
  cases x <;> simp [liftM] at h
  obtain ⟨_,rfl⟩ := h
  simp

private theorem zero_event (e : Event) :
    Progress 0 (modify fun s => {s with events := e :: s.events}) := by
  intro c a d h
  simp at h
  subst d
  simp

private theorem zero_positions (v : FlatProtocol.Level) : Progress 0 (positions v) := by
  unfold positions
  simp only [_root_.Std.Legacy.Range.forIn_eq_forIn_range']
  refine zero_bind (zero_guard _) (fun _ => zero_bind (zero_loop ?_) (fun _ => unchanged _))
  intro i xs
  exact zero_bind zero_challenge (fun _ =>
    zero_bind (zero_loop (fun _ _ => unchanged _)) (fun _ => unchanged _))

private theorem zero_parents (nodes : List (Nat × Bytes)) : Progress 0 (parents nodes) := by
  unfold parents
  refine zero_bind (zero_loop ?_) (fun _ => unchanged _)
  rintro ⟨⟨i,node⟩,j⟩ ⟨prev,acc⟩
  dsimp only
  split
  · exact unchanged _
  · cases h : nodes[j+1]? with
    | none => exact zero_bind (zero_back _) (fun _ => unchanged _)
    | some x =>
      obtain ⟨idx,val⟩ := x
      dsimp only
      split
      · exact zero_bind (unchanged _) (fun _ => unchanged _)
      · exact zero_bind (zero_back _) (fun _ => unchanged _)

private theorem zero_rows (v : FlatProtocol.Level) (root : Bytes) (first : Bool)
    (qs : List Nat) : Progress 0 (openRows v root first qs) := by
  unfold openRows
  simp only [_root_.Std.Legacy.Range.forIn_eq_forIn_range']
  refine zero_bind (zero_loop (fun _ _ =>
    zero_bind (zero_back _) (fun _ => unchanged _))) ?_
  intro a
  refine zero_bind (zero_loop (fun _ _ =>
    zero_bind (zero_parents _) (fun _ => unchanged _))) ?_
  intro b
  exact zero_bind (zero_guard _) (fun _ =>
    zero_bind (zero_map (fun _ => zero_lift _)) (fun _ => zero_event _))

private def bucket (v : FlatProtocol.Level) : Nat :=
  48*v.folds + 24 + if v.final then 24*2^v.remaining + 48*v.remaining else 56

private def before (g : Shape) : Nat :=
  24 * (3*g.logCalls + 28 + 3 + 2 + 16 + 64 + 2*g.highLog + 64 +
    2*g.logCalls + 32 + g.groups)

def body (g : Shape) : Walk Unit := do
  draw (1+g.logCalls)
  rounds g.logCalls 3
  rounds 14 2
  readScalars 3
  draw 4
  readScalars 2
  draw 1
  rounds 8 2
  readScalars 64
  draw 64
  rounds g.highLog 2
  readScalars 64
  draw (g.logCalls + 18)
  rounds g.logCalls 2
  readScalars 32
  draw 5
  readScalars g.groups
  draw 17

def post (v : FlatProtocol.Level) (root : Bytes) : Walk Unit := do
  grind
  let qs ← positions v
  draw 1
  openRows v root (v.folds == 6) qs

def levelsWalk (read : Nat → Walk Bytes) (vs : List FlatProtocol.Level)
    (previous : Bytes) : Walk Unit := do
  let mut root := previous
  for v in vs do
    rounds v.folds 2
    if v.final then
      readScalars (2^v.remaining)
      grind
      let qs ← positions v
      openRows v root false qs
      rounds v.remaining 2
    else
      let next ← read v.remaining
      post v root
      root := next

def route (read : Nat → Walk Bytes) (g : Shape) : Walk Unit := do
  let root ← read g.mu
  body g
  levelsWalk read (levels g) root

theorem route_reference (g : Shape) : route opening g = schedule g := by
  simp only [route, opening, body, levelsWalk, post, schedule, bind_assoc, pure_bind]

private theorem front_decomposition (g : Shape) :
    frontBytes g = 56 + (before g + ((levels g).map bucket).sum) := by
  unfold frontBytes before bucket
  simp only [show 32+24 = 56 by rfl]
  omega

private theorem stage {k m : Nat} {f : Walk Unit} {g : Unit → Walk Unit}
    (step : Progress m f) (next : Progress (k-m) (g ())) (cost : m ≤ k) :
    Progress k (f >>= g) := by
  rw [← Nat.add_sub_of_le cost]
  exact bind_step step (fun _ => next)

private theorem body_step (g : Shape) : Progress (before g) (body g) := by
  unfold body before
  apply stage (draw_step _)
  apply stage (rounds_step _ _)
  apply stage (rounds_step _ _)
  apply stage (scalars_step _)
  apply stage (draw_step _)
  apply stage (scalars_step _)
  apply stage (draw_step _)
  apply stage (rounds_step _ _)
  apply stage (scalars_step _)
  apply stage (draw_step _)
  apply stage (rounds_step _ _)
  apply stage (scalars_step _)
  apply stage (draw_step _)
  apply stage (rounds_step _ _)
  apply stage (scalars_step _)
  apply stage (draw_step _)
  apply stage (scalars_step _)
  · convert draw_step 17 using 1
    omega
  all_goals omega

private theorem grind_size (c d : Cursor) (run : grind.run c = some ((),d)) :
    d.front.length + 24 = c.front.length ∧ d.back = c.back := by
  by_cases fits : 24 ≤ c.front.length
  · simp [grind,takeFront,guard,fits] at run
    split at run <;> simp [failure_run] at run
    split at run <;> simp [failure_run] at run
    subst d
    simp
    omega
  · simp [grind,takeFront,guard,fits,failure_run] at run

private theorem post_step (v : FlatProtocol.Level) (root : Bytes) : Progress 24 (post v root) := by
  intro c x d run
  cases h : grind.run c with
  | none => simp [post,h] at run
  | some p =>
    obtain ⟨_,b⟩ := p
    obtain ⟨length,back⟩ := grind_size c b h
    cases hp : (positions v).run b with
    | none => simp [post,h,hp] at run
    | some p =>
      obtain ⟨qs,a⟩ := p
      obtain ⟨f,r,_⟩ := zero_positions v b qs a hp
      simp [post,h,hp,draw_run] at run
      obtain ⟨ff,rr,clean⟩ := zero_rows v root (v.folds == 6) qs _ x d run
      rw [(draws_shape ..).1] at ff
      rw [(draws_shape ..).2.1] at rr
      rw [back] at r
      exact ⟨by omega,by omega,fun _ => clean rfl⟩

private def Ordered : List FlatProtocol.Level → Prop
  | [] => True
  | v::vs => v.remaining ≤ 30 ∧ (if v.final then vs = [] else Ordered vs)

private theorem levels_ordered (g : Shape) (bound : g.mu ≤ 30) : Ordered (levels g) := by
  let entries (size : Nat) := fun ((n,i) : Nat × Nat) =>
    let r := g.mu - (6 + 4*i)
    let rate := 1 + 3*i
    FlatProtocol.Level.mk (if i = 0 then 6 else 4) r (r+rate) n
       (if i = 0 then g.lanes else 48) (i+1 == size)
  have aux (xs : List Nat) (start total : Nat) (len : total = xs.length + start) :
      Ordered ((xs.zipIdx start).map (entries total)) := by
    induction xs generalizing start with
    | nil => simp [Ordered]
    | cons n xs ih =>
      simp only [List.zipIdx_cons, List.map_cons, Ordered, entries]
      refine ⟨by omega,?_⟩
      simp only [List.length_cons] at len
      split
      · rename_i last
        simp only [beq_iff_eq] at last
        have : xs = [] := List.length_eq_zero_iff.mp (by omega)
        simp [this]
      · exact ih (start+1) (by omega)
  exact aux (queries g.mu) 0 (queries g.mu).length rfl

private theorem levels_cons (read : Nat → Walk Bytes) (v : FlatProtocol.Level)
    (vs : List FlatProtocol.Level) (root : Bytes) :
    levelsWalk read (v::vs) root = (do
      rounds v.folds 2
      if v.final then
        readScalars (2^v.remaining)
        grind
        let qs ← positions v
        openRows v root false qs
        rounds v.remaining 2
        levelsWalk read vs root
      else
        let next ← read v.remaining
        post v root
        levelsWalk read vs next) := by
  cases final : v.final <;>
    simp only [levelsWalk, List.forIn_cons, final, bind_assoc, pure_bind,
      Bool.false_eq_true, ite_false, ite_true]

private theorem bind_eq {α β : Type} {c : Cursor} {f g : Walk α} {l r : α → Walk β}
    (one : f.run c = g.run c)
    (next : ∀ x d, g.run c = some (x,d) → (l x).run d = (r x).run d) :
    (f >>= l).run c = (g >>= r).run c := by
  cases hg : g.run c with
  | none => simp [one,hg]
  | some p =>
    obtain ⟨x,d⟩ := p
    simpa [one,hg] using next x d hg

private theorem levels_eq (read : Nat → Walk Bytes) (law : OpeningLaw read)
    (vs : List FlatProtocol.Level) (root : Bytes) (c : Cursor) (ordered : Ordered vs)
    (ready : Ready (vs.map bucket).sum c) :
    (levelsWalk read vs root).run c = (levelsWalk opening vs root).run c := by
  induction vs generalizing root c with
  | nil => simp [levelsWalk]
  | cons v vs ih =>
    rw [levels_cons, levels_cons]
    rw [Ordered] at ordered
    refine bind_eq rfl ?_
    intro _ b hb
    by_cases final : v.final = true
    · have last : vs = [] := by simpa [final] using ordered.2
      simp [final,last,levelsWalk]
    · have remaining : Ordered vs := by simpa [final] using ordered.2
      have after : Ready (56 + (24 + (vs.map bucket).sum)) b := by
        apply proceed (rounds_step v.folds 2) _ hb
        have size : (List.map bucket (v::vs)).sum =
            24*2*v.folds + (56 + (24 + (vs.map bucket).sum)) := by
          simp only [List.map_cons,List.sum_cons,show bucket v = 48*v.folds + 24 + 56 by
            simp [bucket,final]]
          omega
        rwa [← size]
      rw [ite_eq_right final, ite_eq_right final]
      refine bind_eq (law _ b ordered.1 (after.weaken (by omega))) ?_
      intro next d hd
      have after_open := proceed (opening_step _) after hd
      refine bind_eq rfl ?_
      intro _ e he
      exact ih next e remaining (proceed (post_step v root) after_open he)

theorem route_eq (read : Nat → Walk Bytes) (law : OpeningLaw read)
    (g : Shape) (bound : g.mu ≤ 30) (seed : Bytes) (p : Slice U8) :
    let c := initial g seed (bytes p)
    (route read g).run c = (schedule g).run c := by
  have ready := fresh_ready g seed p
  rw [front_decomposition] at ready
  rw [← route_reference]
  unfold route
  refine bind_eq (law _ _ bound (ready.weaken (by omega))) ?_
  intro root b hb
  have after := proceed (opening_step _) ready hb
  refine bind_eq rfl ?_
  intro _ d hd
  exact levels_eq read law _ root d (levels_ordered g bound) (proceed (body_step g) after hd)

/-- All commitment openings use the extracted controller. Other checks
    continue to execute the independent reader, including nonce tests,
    position sampling, Merkle path authentication, and final exhaustion. -/
def mixedReplay (k : Nat) (seed : Bytes) (p : Slice U8) : Option (List Event) :=
  TapeOod.finish ((route translated (shape k)).run (initial (shape k) seed (bytes p)))

theorem replay (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024) (seed : Bytes) (p : Slice U8) :
    mixedReplay k seed p = FlatProtocol.replay k seed (bytes p) := by
  obtain ⟨low,high,lanes⟩ := shape_bounds k lo hi
  unfold mixedReplay
  rw [route_eq translated translated_law _ high]
  simp [FlatProtocol.replay, guard, lo, hi, low, high, lanes, TapeOod.finish, initial]

/-- Reuse the hash domain, equation checker and driver. The only change
    is that every opening in the reader runs the translated controller. -/
def kernel : RustRoster.Kernel Unit (List Event) where
  read n seed tail := Result.ok <|
    if 1 ≤ n.val ∧ n.val ≤ 1024 then
      mixedReplay n.val (Hash.hash "FS/init" (Hash.domain marker ++ rootBytes seed)) tail
    else none
  equations := leanKernel.equations

theorem kernel_eq : kernel = leanKernel := by
  unfold kernel leanKernel
  congr 1
  funext n seed p
  by_cases valid : 1 ≤ n.val ∧ n.val ≤ 1024
  · rw [ite_eq_left valid, replay _ valid.1 valid.2]
    rfl
  · rw [ite_eq_right valid]
    simp [readFrom,FlatProtocol.replay,guard,valid]

theorem kernel_laws : Laws kernel (fun _ => Eq) := kernel_eq.symm ▸ lean_laws

open FlatContract

theorem kernel_agreement (c : Config) (r : Request) : run kernel c r = reference c r :=
  agreement kernel_laws c r

theorem kernel_refines : Refines candidate slice64 (run kernel) :=
  portable_refines kernel_laws _

end Compact.Portable.TapeSchedule
