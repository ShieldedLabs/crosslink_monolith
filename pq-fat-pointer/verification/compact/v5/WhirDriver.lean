module
public import WhirRotation

/-! The host callback record uses only the external basis function
    carried by the opening request. Its execution is independent of the
    cursor and event sequence used in the proof. -/
@[expose] public section
namespace Compact.Portable.WhirGlue
open Aeneas Aeneas.Std Result WP RustPilot alloc.vec ScalarBridge RustNonce
open FlatProtocol FlatProtocol.Algebra WhirBatch WhirHost WhirArithmetic WhirReads
open WhirFlow (Session Reader loop extend reply vector element)
set_option maxHeartbeats 1400000
set_option maxRecDepth 2100
noncomputable section

def fresh (t : ReaderNonce.T) : State := ⟨Vec.new Claim,Vec.new E,t⟩

def driver (b : Basis) : WhirFlow.Reader Table where
  sumcheck := loop
  extend := WhirFlow.extend
  next_digest s := reply s id (transcript.Transcript.next_digest s.tape)
  samples s n := do
    let (xs,t) ← transcript.Transcript.samples s.tape n
    ok (vector xs,s.update t)
  next_scalar s := reply s element (transcript.Transcript.next_scalar s.tape)
  next_scalars s n := reply s vector (transcript.Transcript.next_scalars s.tape n)
  grind_check s n := reply s id (transcript.Transcript.grind_check s.tape n)
  sample_queries s d n := do
    let (out,t) ← RustGeometry.positions NativePositions.adapter s.tape d n
    match out with
    | .Ok qs => ok (qs,s.update t)
    | .Err _ => fail .panic
  sample s := do
    let (x,t) ← transcript.Transcript.sample s.tape
    ok (element x,s.update t)
  powers t qs := RustCheckedRows.checked_rows.powers t qs.len
  merkle s root d qs w l :=
    reply s (fun xs => xs) (transcript.Transcript.merkle s.tape root d qs.deref w l)
  batch first rows xs ws := RustCheckedRows.checked_rows.batch (WhirFold.adapter State)
    first rows.deref xs.deref ws.deref
  glue_ood s t start z := append s ⟨t,start,.ood z⟩
  glue_queries s t start n qs ws := append s ⟨t,start,.queries n qs ws⟩
  check_rows first mu xs alphas qs ys := do
    let good ← RustCheckedFold.checked_fold.check_rows first mu xs.deref alphas.deref qs.deref ys.deref
    ok (if good then .Ok () else .Err .WhirFinalQuery)
  full_point := full
  basis _ p lane := initial b p lane
  glue_count := count
  weight := lookup
  eval := WhirFold.eval .MultilinearSize
  add := RustField.add
  mul := RustField.mul
  terminal a b := do
    let ne ← core.cmp.PartialEq.ne.trait_default RustCheckedFold.field.E.Insts.CoreCmpPartialEqE a b
    ok (if ne then .Err .WhirTerminal else .Ok ())

/-- The record is the actual #41 adapter with exactly its six remaining
    closure callbacks instantiated. The equation is definitional. -/
theorem driver_eq (p : WhirFlow.Input) (n : Nat) (b : Basis) :
    WhirFlow.driver p (kept n) (driver b) = driver b := rfl

theorem fresh_ok (t : ReaderNonce.T) (n : Nat) :
    point (fresh t).folds = [] ∧ kept n (fresh t).host [] := by
  simp [fresh,point,kept]

theorem glue (g : Shape) (range : 18 ≤ g.mu ∧ g.mu ≤ 30)
    (p : WhirFlow.Input) (b : Basis) (basis : Weight) (applies : Applies b g.mu basis) :
    Glue (driver b) (WhirFlow.image p (kept g.mu)) g p.first basis := by
  constructor
  · intro s pt ds es t start z now space offset len
    exact pushOOD now space t start z offset len
  · intro s pt ds es t start mu qs ws q v now space offset size _ rem indices powers
    exact pushQueries now space range.2 t start mu qs ws q v offset size rem indices powers
  · intro s pt ds tail now size
    exact full_ok now tail size range.2
  · intro s pt ds xs now valid
    exact ⟨count_ok now.ready.2.1,lookup_ok now.ready.2.1 valid⟩
  · intro s pt ds xs _ valid
    exact initial_ok applies (by omega) xs valid

end
end Compact.Portable.WhirGlue
