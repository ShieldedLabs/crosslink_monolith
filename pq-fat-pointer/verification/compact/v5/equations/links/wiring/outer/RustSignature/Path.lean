module
public import RustSignature.Funs
public import DigestWindow.Native
@[expose] public section
namespace RustSignature
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup FlatProtocol FlatSpec
open Compact.Portable RustPilot
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 700000

abbrev State := Builder Evaluation
def eval : Wiring Evaluation := ⟨apply_zero,apply_key,apply_fix,apply_copy⟩
def back (b : NativePlan.Machine) : State := ⟨b.sink,b.key,b.next⟩
def pass (b : State) : NativePlan.Machine := ⟨b.sink,b.key,b.next⟩
def pathBack (b : PathStep.Builder Evaluation) : State := ⟨b.sink,b.key,b.next⟩
def pathPass (b : State) : PathStep.Builder Evaluation := ⟨b.sink,b.key,b.next⟩
def project (p : RustPaths.Path) : Path := ⟨p.pk,p.digest,p.messages⟩

theorem call_eq (b : State) (v : U64) (n : Idx) :
    b.call eval v n =
      (do let r ← RustCall.root RustCall.evaluation (pass b) v n
          ok (r.1,back r.2)) := by
  simp only [Builder.call,RustCall.root,RustCall.Builder.call,eval,RustCall.evaluation,
    pass,back,Std.bind_assoc,bind_ok]
  rfl

theorem call_path (b : State) (v : U64) (n : Idx) :
    b.call eval v n =
      (do let r ← PathStep.Builder.call PathStep.eval (pathPass b) v n
          ok (r.1,pathBack r.2)) := by
  simp only [Builder.call,PathStep.Builder.call,eval,PathStep.eval,
    pathPass,pathBack,Std.bind_assoc,bind_ok]
  rfl

theorem path_step (b : State) (prev : Idx) (index base : U64)
    (shift height h : U32) (hh : h < height) (delta : U32) (dh : h + 1#u32 = ok delta) :
    b.path_loop eval prev index base shift height h =
      (do let z ← PathStep.root PathStep.eval (pathPass b) prev index base shift delta
          Builder.path_loop eval (pathBack z.2) z.1.1 z.1.2 base shift height delta) := by
  rw [Builder.path_loop,ite_eq_left hh,dh,bind_ok]
  simp only [PathStep.root,PathStep.Builder.iteration,call_path,lift,Std.bind_assoc,bind_ok]
  congr 1;funext i
  congr 1;funext j
  congr 1;funext z; rcases z with ⟨a,t⟩
  erw [Std.bind_assoc]
  simp only [Std.bind_assoc,bind_ok];rfl

theorem path_loop (n : Nat) (b : State) (prev : Idx) (index base : U64)
    (shift height h : U32) (hh : h.val+n = height.val) (bound : height.val < 16) :
    b.path_loop eval prev index base shift height h =
      (do let z ← PathStep.walk (pathPass b) prev index base shift h.val n
          ok (z.1,pathBack z.2)) := by
  induction n generalizing b prev index h with
  | zero =>
    have ge : ¬h < height := by change ¬h.val < height.val;omega
    rw [Builder.path_loop,ite_eq_right ge,PathStep.walk,bind_ok];rfl
  | succ n ih =>
    have lt : h < height := by change h.val < height.val;omega
    obtain ⟨d,hd,dv⟩ := RustYmm.of_spec (U32.add_spec (x:=h) (y:=1#u32) (by scalar_tac))
    change d.val = h.val+1 at dv
    have de : PathStep.number (h.val+1) = d := by
      apply UScalar.eq_of_val_eq
      rw [PathStep.number_eq _ (by omega),dv]
    rw [path_step _ _ _ _ _ _ _ lt _ hd,PathStep.walk,de,Std.bind_assoc]
    congr 1
    funext z
    rw [ih _ _ _ d (by omega),dv];rfl
end
end RustSignature
