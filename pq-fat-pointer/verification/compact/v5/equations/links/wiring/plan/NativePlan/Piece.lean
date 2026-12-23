module
public import NativePlan.Signature
public import LinkRun.Control
@[expose] public section
namespace NativePlan
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup RustCall FlatProtocol PlanCost
open RustEval.Window FatPointer.Wiring
open scoped FlatTranspose
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 600000

structure Input where
  id : FlatSpec.Bytes
  pk : FlatSpec.Bytes
  hints : FlatSpec.Bytes
  index : Nat

def initialState (s : Input) (r e d : Grid) : Machine :=
  ⟨initial r e d (keyOf s.pk),keyOf s.id,0#usize⟩

def spec (s : Input) :=
  (((Algebra.signature s.id s.pk s.hints).run {}).2,s.index)

theorem piece (s : Input) (r e : Grid) :
    ∃ (t : Machine) (a : Piece),
      (script s.pk s.hints).run (initialState s r e (diag r e)) = ok ((),t) ∧
      t.next.val = 561 ∧ t.key = keyOf s.pk ∧
      a.index = s.index ∧ a.sharedKey = keyOf s.pk ∧
      run (initialState s r e (diag r e)).sink a.commands = ok t.sink ∧ plan a = spec s := by
  have h : ∀ i : Row, RustEval.get (diag r e) i = RustEval.get r i * RustEval.get e i := by
    intro i
    rw [diag,read_make]
  obtain ⟨⟨⟩,t,cs,ht,_,tn,tk,ta,_,tp⟩ :=
    signature_ok s.id s.pk s.hints (initialState s r e (diag r e)) rfl rfl
      (init_ok r e _ _ h)
  refine ⟨t,⟨s.index,keyOf s.pk,cs⟩,ht,tn,tk,rfl,rfl,ta,?_⟩
  change (Algebra.signature s.id s.pk s.hints).run {} = _ at tp
  simp only [plan,spec,tp,planned,tn]

def build (s : Input) (r e d : Grid) : Result Evaluation := do
  let t ← (script s.pk s.hints).run (initialState s r e d)
  if t.2.next.val = 561 then ok t.2.sink else fail .panic

def process (m : Backend) (p q : List E) (s : Input) : Result Evaluation := do
  let rs ← window m p (561*s.index) 561
  let es ← window m q (561*s.index) 561
  let ds ← chunks m (fun i => rs[i]?.getD zero) (fun i => es[i]?.getD zero) 0 561
  build s (toGrid rs) (toGrid es) (toGrid ds)

def Corresponds (p q : List E) (s : Input) (a : Piece) :=
  plan a = spec s ∧
  (∀ m, fits p q a → process m p q s = worker m p q a)

theorem entry (p q : List E) (hp : 10 ≤ p.length) (hq : 10 ≤ q.length)
    (s : Input) : ∃ a, Corresponds p q s a := by
  obtain ⟨t,a,ht,tn,tk,ai,ak,ta,ha⟩ := piece s (rows p s.index) (rows q s.index)
  refine ⟨a,ha,?_⟩
  intro m h
  rw [worker_ok m p q a hp hq h]
  obtain ⟨h1,h2⟩ := h
  rw [ai] at h1 h2
  rw [process,window_ok m p _ _ hp (by omega),bind_ok,window_ok m q _ _ hq (by omega),
    bind_ok,chunks_eq,bind_ok,grid_eq,grid_eq,grid_diag]
  simp only [build,ht,bind_ok,tn,ite_true,execute,ai,ak]
  exact ta.symm
end
end NativePlan
