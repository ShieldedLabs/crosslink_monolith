module
import all Init.Control.State
import all Init.Control.Option
import all PhysicalTape
public import PhaseRoute
public import IntroRoute
public import PositionMachine

/-!
One concrete interpretation of the callback laws. The prelude's translated
rounds, draws and value operations are reused. PositionMachine runs both
translated position loops on the physical sampler. Other callbacks use
the physical operations directly. This models their observable reader effects,
without a claim about an unextracted native callback's internal error state.
-/
@[expose] public section
namespace Compact.Portable.PhaseAdapter
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP
open FlatProtocol FlatSpec PhysicalTape
set_option maxHeartbeats 900000

/-- A rejected program exposes no state. Use the input state as the unused
    component of its reply. PhaseRoute.checked erases this component. -/
def reply {A : Type} (p : Program A) : PhasePlan.Op State Unit A := fun s => do
  let out ← execute p s
  match out with
  | none => ok (.Err (),s)
  | some (a,t) => ok (.Ok a,t)

theorem reply_eq {A : Type} (p : Program A) : PhaseRoute.checked (reply p) = p := by
  have eq (s : State) : execute (PhaseRoute.checked (reply p)) s = execute p s := by
    simp only [PhaseRoute.checked,reply,exec_primitive,Aeneas.Std.bind_assoc]
    conv => rhs; rw [← Aeneas.Std.bind_pure (execute p s)]
    apply congrArg (Aeneas.Std.bind (execute p s))
    funext a
    rcases a with _ | ⟨a,t⟩ <;> simp only [bind_ok,uncurry_apply_pair]
  exact funext eq

/-- Only a 64-word initial width or the unchanged row width is used.
    If a later unpadded row were itself 64 words, either spelling inserts
    exactly zero bytes and records the very same ordered opening. -/
theorem padded (v : FlatProtocol.Level) (root : Bytes) (qs : List Nat) :
    PhysicalChecks.openRows v root ((if v.folds == 6 then 64 else v.words) == 64) qs =
      PhysicalChecks.openRows v root (v.folds == 6) qs := by
  cases h : v.folds == 6
  · by_cases wide : v.words = 64
    · simp [PhysicalChecks.openRows,wide]
    · simp [show (v.words == 64) = false by simpa using wide]
  · rfl

def adapter (v : FlatProtocol.Level) : PhaseRoute.Reader Unit where
  rounds s n w := RustIntro.rounds IntroRoute.adapter s n w
  values s w := IntroRoute.adapter.values s w
  block s n := reply (block n.val) s
  nonce s bits := if bits = 17#u32 then reply PhysicalChecks.nonce s else fail .panic
  positions s d c := reply (PositionMachine.invoke d c) s
  draw_one s := RustIntro.draw IntroRoute.adapter s 1#usize
  «open» s root d qs w p :=
    reply (PhysicalChecks.openRows {v with depth := d.val, words := w.val}
      root (p.val == 64) qs) s

private theorem intro_eq (f : IntroRoute.Op) :
    PhaseRoute.checked f = IntroRoute.checked f := by
  have eq (s : State) : execute (PhaseRoute.checked f) s = execute (IntroRoute.checked f) s := by
    simp only [PhaseRoute.checked,IntroRoute.checked,exec_primitive]
    apply congrArg (Aeneas.Std.bind (f s))
    funext a
    rcases a with ⟨(_ | _),t⟩ <;> rfl
  exact funext eq

theorem laws (v : FlatProtocol.Level) : PhaseRoute.Laws (adapter v) v := by
  constructor
  · intro n
    rw [intro_eq]
    simp only [adapter,IntroPlan.rounds_eq]
    exact IntroRoute.rounds_eq n.val 2#usize
  · intro n
    rw [intro_eq]
    exact IntroRoute.values_eq n
  · intro n
    exact reply_eq (block n.val)
  · simp only [adapter,ite_true,reply_eq]
  · intro d c hd hc
    simp only [adapter,reply_eq,PositionMachine.invoke_eq v d c hd hc]
  · simp only [adapter,IntroPlan.draw_eq]
    exact IntroRoute.draws_eq 1
  · intro root qs d w p hd hw hp
    simp only [adapter,hd,hw,hp,reply_eq]
    exact padded v root qs

def invoke (v : FlatProtocol.Level) (root : Bytes) (data : RustLevel.Schedule) (count : Usize) :=
  PhaseRoute.invoke (adapter v) root data count

theorem invoke_eq (v : FlatProtocol.Level) (root : Bytes) (data : RustLevel.Schedule) (count : Usize)
    (agree : PhasePlan.Matches v data count) :
    invoke v root data count = PhaseRoute.step v root :=
  PhaseRoute.invoke_eq (laws v) root data count agree

theorem continue_eq (v : FlatProtocol.Level) (root : Bytes) (data : RustLevel.Schedule)
    (count : Usize) (agree : PhasePlan.Matches v data count) (tail : List FlatProtocol.Level) :
    (do let next ← invoke v root data count
        PositionRoute.phases tail (next.getD root)) = PositionRoute.phases (v::tail) root :=
  PhaseRoute.continue_eq (laws v) root data count agree tail

theorem continue_exact (v : FlatProtocol.Level) (root : Bytes) (data : RustLevel.Schedule)
    (count : Usize) (agree : PhasePlan.Matches v data count) (tail : List FlatProtocol.Level)
    (bounds : ∀ w ∈ v::tail, w.remaining ≤ 30 ∧ 0 < w.count) :
    Clean (do let next ← invoke v root data count
              PositionRoute.phases tail (next.getD root))
      (TapeSchedule.levelsWalk TapeOod.opening (v::tail) root) := by
  rw [continue_eq _ _ _ _ agree,PositionRoute.phases_eq]
  exact PhysicalRoute.phases_exact _ root bounds

end Compact.Portable.PhaseAdapter
