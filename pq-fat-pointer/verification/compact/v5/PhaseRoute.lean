module
import all Init.Control.State
import all Init.Control.Option
import all PhysicalTape
import all TapeBufferReader
public import PhasePlan
public import PositionRoute

/-!
Project one Rust controller into the physical reader. The projection discards
a normal error payload only at the physical program boundary. PhasePlan.run_eq
retains that payload and the exact reader state, for any implementation.
-/
@[expose] public section
namespace Compact.Portable.PhaseRoute
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP
open FlatProtocol FlatSpec PhysicalTape PhasePlan
set_option maxHeartbeats 1000000
set_option maxRecDepth 2048

variable {E A B : Type}

abbrev Reader (E : Type) := RustPhase.Reader State E Bytes (List Nat)

def checked (f : Op State E A) : Program A := primitive fun t => do
  let (a,u) ← f t
  match a with
  | .Ok x => ok (some (x,u))
  | .Err _ => ok none

def forced (f : State → Result State) : Program Unit := primitive fun t => do
  let u ← f t
  ok (some ((),u))

private theorem eq_exec {p q : Program A}
    (law : ∀ t, execute p t = execute q t) : p = q := funext law

theorem checked_ret (a : A) : checked (E := E) (ret a) = pure a := by
  apply eq_exec
  intro t
  simp only [checked,ret,exec_primitive,bind_ok,uncurry_apply_pair]
  rfl

theorem checked_chain (f : Op State E A) (k : A → Op State E B) :
    checked (chain f k) = (checked f >>= fun x => checked (k x)) := by
  apply eq_exec
  intro t
  rw [PhysicalTape.bind_run]
  simp only [checked,chain,exec_primitive,Aeneas.Std.bind_assoc]
  apply congrArg (Aeneas.Std.bind (f t))
  funext z
  rcases z with ⟨(_ | _),u⟩ <;> simp only [uncurry_apply_pair,bind_ok]

private theorem checked_delay (f : State → Result State) (g : Op State E A) (last : Bool) :
    checked (fun s => do let t ← (if last then ok s else f s); g t) =
      (do (if last then pure () else forced f); checked g) := by
  cases last
  · apply eq_exec
    intro s
    simp only [Bool.false_eq_true,ite_false]
    rw [PhysicalTape.bind_run]
    simp only [checked,forced,exec_primitive,Aeneas.Std.bind_assoc]
    apply congrArg (Aeneas.Std.bind (f s))
    funext u
    simp only [bind_ok]
  · simp only [ite_true,bind_ok,pure_bind]

/-- Only the actual call signatures used by a phase are required.
    The callback can consume the cached challenge or reject. No success
    premise, deduplication or independence of successive states is assumed. -/
structure Laws (r : Reader E) (v : FlatProtocol.Level) : Prop where
  rounds : ∀ n, checked (fun s => r.rounds s n 2#usize) = PhysicalTape.rounds n.val 2
  values : ∀ n, checked (fun s => r.values s n) = nextValues n.val
  block : ∀ n, checked (fun s => r.block s n) = PhysicalTape.block n.val
  nonce : checked (fun s => r.nonce s 17#u32) = PhysicalChecks.nonce
  positions : ∀ d c, d.val = v.depth → c.val = v.count →
      checked (fun s => r.positions s d c) = PositionRoute.positions v
  draw : forced r.draw_one = draws 1
  rows : ∀ root qs d w p, d.val = v.depth → w.val = v.words →
      p.val = (if v.folds == 6 then 64 else v.words) →
      checked (fun s => r.«open» s root d qs w p) =
        PhysicalChecks.openRows v root (v.folds == 6) qs

variable {r : Reader E} {v : FlatProtocol.Level}

theorem opening_exact (law : Laws r v) (root : Bytes) (d c w p : Usize) (last : Bool)
    (hd : d.val = v.depth) (hc : c.val = v.count) (hw : w.val = v.words)
    (hp : p.val = if v.folds == 6 then 64 else v.words) :
    checked (opening r root d c w p last) = (do
      let qs ← PositionRoute.query v
      (if last then pure () else draws 1)
      PhysicalChecks.openRows v root (v.folds == 6) qs) := by
  have tail (qs : List Nat) := checked_delay r.draw_one (fun s => r.«open» s root d qs w p) last
  simp only [opening,checked_chain,law.nonce,law.positions _ _ hd hc,tail,law.draw,
    law.rows root _ d w p hd hw hp,PositionRoute.query,bind_assoc]

def invoke (r : Reader E) (root : Bytes) (data : RustLevel.Schedule) (count : Usize) :
    Program (Option Bytes) := checked fun s => RustPhase.run r s root data count

/-- Direct factorization of PositionRoute.phases. None keeps the old root
    for the continuation after the last residual rounds. -/
def step (v : FlatProtocol.Level) (root : Bytes) : Program (Option Bytes) := do
  PhysicalTape.rounds v.folds 2
  if v.final then
    nextValues (2^v.remaining)
    let qs ← PositionRoute.query v
    PhysicalChecks.openRows v root false qs
    PhysicalTape.rounds v.remaining 2
    pure none
  else
    let next ← block v.remaining
    PositionRoute.post v root
    pure (some next)

theorem invoke_eq (law : Laws r v) (root : Bytes) (data : RustLevel.Schedule) (count : Usize)
    (agree : Matches v data count) : invoke r root data count = step v root := by
  obtain ⟨f,n,d,w,p,last⟩ := data
  obtain ⟨hf,hn,hd,hc,hw,hp,ht,shift⟩ := agree
  unfold invoke step
  have op := opening_exact law root d count w p
  simp only [run_eq,phase,checked_chain,law.rounds,hf,ht]
  by_cases final : v.final = true
  · obtain ⟨notFirst,safe⟩ := shift final
    obtain ⟨size,eq,exactSize⟩ := TapeBufferReader.found safe
    have noPad : (v.folds == 6) = false := by simp [notFirst]
    simp only [final,ite_true,eq,bind_ok,checked_chain,checked_ret,law.values,exactSize,
      op true hd hc hw hp,noPad,law.rounds,hn,pure_bind,bind_assoc]
  · simp only [final,ite_false,checked_chain,checked_ret,law.block,hn,op false hd hc hw hp,
      Bool.false_eq_true,PositionRoute.post,bind_assoc]

theorem continue_eq (law : Laws r v) (root : Bytes) (data : RustLevel.Schedule) (count : Usize)
    (agree : Matches v data count) (tail : List FlatProtocol.Level) :
    (do let next ← invoke r root data count
        PositionRoute.phases tail (next.getD root)) = PositionRoute.phases (v::tail) root := by
  rw [invoke_eq law _ _ _ agree,PositionRoute.phases]
  unfold step
  split <;> simp only [bind_assoc,pure_bind,Option.getD_none,Option.getD_some]

theorem physical_eq (law : Laws r v) (root : Bytes) (data : RustLevel.Schedule) (count : Usize)
    (agree : Matches v data count) (tail : List FlatProtocol.Level) :
    (do let next ← invoke r root data count
        PhysicalRoute.phases tail (next.getD root)) = PhysicalRoute.phases (v::tail) root := by
  simp only [← PositionRoute.phases_eq]
  exact continue_eq law root data count agree tail

end Compact.Portable.PhaseRoute
