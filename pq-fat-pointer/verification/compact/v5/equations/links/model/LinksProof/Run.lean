module
import all TapeBufferReader
public import LinkReference
public import LinksProof.Read
@[expose] public section
namespace RustLinksTape
open Aeneas Aeneas.Std Result WP
open FlatSpec FlatProtocol
open FlatProtocol.Algebra (Point Round dot fold mle)
open Compact.Portable Compact.Portable.NativeInitial Compact.Portable.LinkTape
open RustPackDot (value)
noncomputable section
set_option maxHeartbeats 2200000
set_option maxRecDepth 2700

def subsequent {g : Shape} (d : Data g) := d.values.map Event.value ++ d.ring.map Event.challenge

def Valid {g : Shape} (d : Data g) (raw : Bytes) (last : Cursor)
    (y : Option (Scalar × Vector Scalar 18)) (r : Reply) (t : ops.Transcript) : Prop :=
  match Lite.head d y with
  | none => ∃ e, r = .Err e
  | some (p,x) =>
    ∃ point v, r = .Ok (point,v) ∧ point.val.map value = p ∧ value v = x ∧
      Pending raw last t (subsequent d)

def evalView (v : core.result.Result (F × Array F 18#usize) ops.VerifierError) :
    Option (Scalar × Vector Scalar 18) :=
  match v with
  | .Err _ => none
  | .Ok (b,ws) => some (value b,Vector.ofFn fun i => value (ws.val.get ⟨i.val, by simpa using i.isLt⟩))

def lineEvents {g : Shape} (d : Data g) : List Event :=
  d.rounds.flatMap WhirTape.encode ++ d.last.map Event.value ++
    d.point.map Event.challenge ++ subsequent d

theorem controller {α : Type} (eval : Eval α) (env : α) (t : ops.Transcript)
    (log : Usize) {g : Shape} (d : Data g) {raw : Bytes} {last : Cursor}
    (geometry : log.val = g.logCalls) (room : 8 + g.logCalls ≤ Usize.max)
    (pending : Pending raw last t (lineEvents d))
    (witness : Option (Scalar × Vector Scalar 18))
    (law : ∀ p : Slice F, p.val.map value = Lite.reversePoint d →
      spec (eval.call_once env p) fun out => evalView out = witness) :
    spec (verify_dot eval t log env) fun (r,u) => Valid d raw last witness r u := by
  have prep : Pending raw last t (d.rounds.flatMap WhirTape.encode ++
      (d.last.map Event.value ++ (d.point.map Event.challenge ++ subsequent d))) := by
    simpa only [lineEvents,List.append_assoc] using pending
  obtain ⟨rounds,t₁,point,opened,chosen,order,dims,next,folded⟩ :=
    collected d.rounds log (geometry.trans d.nrounds.symm) prep
  rw [works_exact]
  unfold works
  rw [opened,bind_ok]
  change spec (continueWith (.Ok rounds) t₁ _) _
  rw [continueGood]
  rw [chosen,bind_ok]
  have pv : point.deref.val = point.val := by simp [alloc.vec.Vec.deref]
  apply spec_bind (law point.deref (by rw [pv,order]; rfl))
  intro ans ev
  cases ans with
  | Err e =>
    rw [continueBad,spec_ok]
    simpa [Valid,← ev,evalView,Lite.head]
  | Ok cw =>
    obtain ⟨constant,weights⟩ := cw
    rw [continueGood]
    obtain ⟨claim,claimRun,claimEq⟩ := folded constant
    dsimp only
    rw [claimRun,bind_ok]
    obtain ⟨values,t₂,valueRun,valueEq,rest⟩ := readValues 32#usize d.nlast next
    rw [valueRun,bind_ok]
    change spec (continueWith (.Ok values) t₂ _) _
    rw [continueGood]
    have len : values.val.length = 32 := by
      simpa only [List.length_map,d.nlast] using congrArg List.length valueEq
    apply spec_bind (alloc.vec.Vec.index_RangeTo_spec values ⟨IO⟩ (by rw [IO]; change 18 ≤ values.val.length; omega))
    rintro used ⟨range,_⟩
    apply spec_bind (dotIn eval weights.to_slice used)
    intro checked checkedEq
    have left : (used.val.map wordValue) = d.last.take 18 := by
      rw [range]
      simp [IO,List.slice,List.map_take,valueEq]
    have w : weights.to_slice.val.map value = (Vector.ofFn (fun i : Fin 18 =>
      value (weights.val.get ⟨i.val, by simpa using i.isLt⟩))).toList := by
      apply List.ext_getElem
      · simp [Array.to_slice,Array.from_val]
      · intro i h1 h2
        simp [Array.to_slice,Array.from_val,List.getElem_map]
    rw [left,w] at checkedEq
    change evalView (.Ok (constant,weights)) = witness at ev
    change spec (Aeneas.Std.bind (ok (value claim == value checked)) _) _
    rw [bind_ok,claimEq,checkedEq]
    split
    · rename_i good
      obtain ⟨small,t₃,samples,smallEq,trace⟩ := readSamples 5#usize d.npoint rest
      rw [samples,bind_ok]
      have sm : small.val.length = 5 := by
        simpa only [List.length_map,d.npoint] using congrArg List.length smallEq
      have smallView : small.deref.val = small.val := by simp [alloc.vec.Vec.deref]
      have vs : values.deref.val = values.val := by simp [alloc.vec.Vec.deref]
      apply spec_bind (RustEqChecked.valuesChecked small.deref (by
        rw [smallView,sm]
        exact lt_of_lt_of_le (by decide) System.Platform.le_numBits))
      intro eq eqVals
      apply spec_bind (dotOut eval eq.deref values.deref)
      intro opening openingEq
      have eqView : eq.deref.val = eq.val := by simp [alloc.vec.Vec.deref]
      have tbl : eq.val.map value = (List.range 32).map (Algebra.atIndex d.point) := by
        change eq.val.map value = (List.range (2 ^ small.deref.val.length)).map
          (Algebra.atIndex (small.deref.val.map value)) at eqVals
        rw [smallView,sm,smallEq] at eqVals
        exact eqVals
      have asMle : value opening = mle d.last d.point := by
        rw [openingEq,eqView,vs,tbl,valueEq,RustPackPoints.dot_comm,RustPackTape.dot_mle]
        · simp [d.nlast]
        · intro x hx
          have hx' : x ∈ eq.val.map value := by rw [tbl]; exact hx
          obtain ⟨_,_,rfl⟩ := List.mem_map.mp hx'
          exact ScalarBridge.scalar_lt _
        · intro x hx
          have hx' : x ∈ values.val.map wordValue := by rw [valueEq]; exact hx
          obtain ⟨_,_,rfl⟩ := List.mem_map.mp hx'
          exact ScalarBridge.scalar_lt _
      have grouped := extendPoint small point.deref (by rw [sm,pv,dims,geometry]; omega)
      exact (by
        simpa only [Aeneas.Std.bind_assoc] using
          (spec_bind grouped (Pₖ := fun x => Valid d raw last witness x.1 x.2)
            (k := fun out => ok (.Ok (out,opening),t₃)) (by
              intro out final
              rw [spec_ok]
              have head : Lite.head d witness = some (Lite.low d,mle d.last d.point) := by
                rw [← ev,evalView,Lite.head]
                simpa [Lite.first,List.get_eq_getElem] using good
              unfold Valid
              rw [head]
              refine ⟨out,opening,rfl,?_,asMle,trace⟩
              rw [final,pv,order,smallEq]
              rfl)))
    · rename_i bad
      rw [spec_ok]
      have head : Lite.head d witness = none := by
        rw [← ev,evalView,Lite.head]
        simpa [Lite.first,List.get_eq_getElem] using bad
      simp [Valid,head]

end
end RustLinksTape
