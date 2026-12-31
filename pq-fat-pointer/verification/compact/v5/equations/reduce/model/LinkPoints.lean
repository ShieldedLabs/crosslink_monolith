module
public import LinkReference
public import Points.Run
public import RustLayout.Getters

/-! Use the accepted link point and value to instantiate the native grouped-point reader. -/
@[expose] public section
namespace Compact.Portable.LinkTape.Lite
open Aeneas Aeneas.Std Result WP FlatSpec FlatProtocol NativeExit RustPilot
open FlatProtocol.Algebra (Point mle)
open RustPackDot (value)
noncomputable section
set_option maxHeartbeats 1500000
set_option maxRecDepth 2400

variable {g : Shape} {d : Data g} {p : Slice RustPackPoints.ops.F192}
    {target : RustPackPoints.ops.F192} {ev : Option (Scalar × Vector Scalar 18)}
    {block high groups : Usize}

def pointLayout : RustPackPoints.ops.HashLayout RustInstance.Instance :=
  ⟨Layout.getters.high_log,Layout.getters.block_log,Layout.getters.groups⟩

theorem pointGetters {ctx : RustInstance.Instance} {i : Input} (h : NativeInstance.Matches ctx i) :
    ∃ block high groups,
      pointLayout.block_log ctx = ok block ∧ pointLayout.high_log ctx = ok high ∧
      pointLayout.groups ctx = ok groups ∧
      block.val = (shape i.s.signers.card).blockLog ∧ high.val = (shape i.s.signers.card).highLog ∧
      groups.val = (shape i.s.signers.card).groups := by
  obtain ⟨_,_,_,b,n,w,_,_,_,eb,en,eh,_,_,ab,an,ah,_⟩ := Layout.getters_exact h
  exact ⟨b,w,n,eb,eh,en,ab,ah,an⟩

theorem head_values {q : Point} {x : Scalar} (h : head d ev = some (q,x)) :
    q = low d ∧ x = mle d.last d.point := by
  cases ev with
  | none => contradiction
  | some cw =>
    obtain ⟨c,w⟩ := cw
    cases ok : first d c w <;> simp [head,ok] at h
    exact ⟨h.1.symm,h.2.symm⟩

theorem head_width (h : head d ev = some (p.val.map value,value target)) :
    p.val.length = 8 + g.logCalls := by
  rw [← List.length_map (f := value), (head_values h).1, width]

theorem pointBounds (b : Layout.Bounds g) (hb : block.val = g.blockLog)
    (hh : high.val = g.highLog) (hn : groups.val = g.groups)
    (h : head d ev = some (p.val.map value,value target)) :
    RustPackPoints.Bounds p block high groups := by
  have geom := Layout.geometry b (head_width h) hn hb hh
  refine ⟨geom.pivot,geom.indexBits,geom.partition,?_,?_⟩
  · rw [← UScalarTy.Usize_numBits_eq]
    exact geom.hdim
  · rw [hb,hh,b.width]
    exact b.mu.2.trans (by scalar_tac)

theorem point_count (d : Data g) (hn : groups.val = g.groups) :
    d.values.length = groups.val := d.nvalues.trans hn.symm

/-- The native equality uses the accepted target, not a fresh evaluation. -/
theorem point_guard (hb : block.val = g.blockLog)
    (h : head d ev = some (p.val.map value,value target)) :
    (mle d.values (RustPackPoints.upper p block.val) == value target) = second d := by
  obtain ⟨hp,hx⟩ := head_values h
  rw [RustPackPoints.upper,hp,hb,upper,hx]
  rfl

theorem point_claims (hb : block.val = g.blockLog) (hh : high.val = g.highLog)
    (h : head d ev = some (p.val.map value,value target)) :
    RustPackPoints.output (RustPackPoints.lower p block.val) high.val d.values = claims d := by
  rw [RustPackPoints.lower,(head_values h).1,hb,hh,lower]
  rfl

/-- Project the native reply while retaining its precise rejection code. -/
def viewed (out : RustPackPoints.Answer) (answer : Option (List (Point × Scalar))) : Prop :=
  match answer with
  | none => out = .Err 1#u8
  | some xs => ∃ entries, out = .Ok entries ∧ entries.val.map RustPackPoints.view = xs

theorem pointOutput (hb : block.val = g.blockLog) (hh : high.val = g.highLog)
    (h : head d ev = some (p.val.map value,value target)) (out : RustPackPoints.Answer) :
    (if mle d.values (RustPackPoints.upper p block.val) == value target then
        ∃ entries, out = .Ok entries ∧ entries.val.map RustPackPoints.view =
          RustPackPoints.output (RustPackPoints.lower p block.val) high.val d.values
      else out = .Err 1#u8) =
    viewed out (points g d.values (p.val.map value) (value target)) := by
  rw [point_guard hb h,point_claims hb hh h,(head_values h).1,(head_values h).2,points_run]
  cases second d <;> rfl

theorem pointDecision (h : head d ev = some (p.val.map value,value target)) :
    points g d.values (p.val.map value) (value target) = decision d ev := by
  rw [decision,h]
  rfl

theorem pointWords (hb : block.val = g.blockLog) (hh : high.val = g.highLog)
    (h : head d ev = some (p.val.map value,value target))
    (xs : List RustPackPoints.ops.E) (hv : xs.map RustPackPoints.wordValue = d.values) :
    RustPackPoints.expected (RustPackPoints.lower p block.val) high.val xs 0 = claims d := by
  rw [RustPackPoints.as_output,hv,point_claims hb hh h]

/-- Supply all dimensions and capacity obligations from the constructed instance. -/
theorem pointArgs {ctx : RustInstance.Instance} {i : Input} (formed : NativeInstance.Matches ctx i)
    {data : Data (shape i.s.signers.card)}
    (h : head data ev = some (p.val.map value,value target)) :
    ∃ block high groups,
      pointLayout.block_log ctx = ok block ∧ pointLayout.high_log ctx = ok high ∧
      pointLayout.groups ctx = ok groups ∧
      block.val = (shape i.s.signers.card).blockLog ∧ high.val = (shape i.s.signers.card).highLog ∧
      groups.val = (shape i.s.signers.card).groups ∧
      RustPackPoints.Bounds p block high groups ∧ data.values.length = groups.val := by
  obtain ⟨b,w,n,eb,ew,en,hb,hw,hn⟩ := pointGetters formed
  exact ⟨b,w,n,eb,ew,en,hb,hw,hn,
    pointBounds (Layout.bounds (Layout.supported i)) hb hw hn h,point_count data hn⟩

end
end Compact.Portable.LinkTape.Lite
