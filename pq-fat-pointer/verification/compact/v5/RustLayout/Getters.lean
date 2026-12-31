module
import all TapeBufferReader
public import RustLayout.Integer
public import ReduceShape
public import Reduce.Types

/-!
The default HashLayout methods and concrete Instance implementation are
extracted together. Only the nominal record types differ between the
constructor, layout, and reduction projections. Copy each field directly.
-/
@[expose] public section
namespace Compact.Portable.NativeExit.Layout
open Aeneas Aeneas.Std Result WP RustPilot FlatProtocol
set_option maxHeartbeats 1800000
set_option maxRecDepth 2400

def asLayout (i : RustInstance.Instance) : RustLayout.Instance := ⟨i.key,i.paths,i.seed⟩

def getters : RustLayout.HashLayout RustInstance.Instance :=
  let h := RustLayout.Instance.Insts.Rust_layoutHashLayout
  ⟨h.active ∘ asLayout,h.log ∘ asLayout,h.block_log ∘ asLayout,
    h.groups ∘ asLayout,h.high_log ∘ asLayout,h.shape ∘ asLayout⟩

def shapeOf (ctx : RustInstance.Instance) : Result RustReduceStack.ops.StackShape := do
  let g ← getters.shape ctx
  ok ⟨g.mu,g.n_lanes⟩

theorem active {i : Input} {ctx : RustInstance.Instance} (formed : NativeInstance.Matches ctx i) :
    getters.active ctx ⦃ calls => calls.val = 561 * i.s.signers.card ⦄ := by
  change (ctx.paths.len * RustLayout.wiring.CALLS) ⦃ calls => _ ⦄
  rw [RustLayout.wiring.CALLS]
  have len : ctx.paths.len.val = i.s.signers.card := formed.count
  have n := (supported i).2
  apply spec_mono (Usize.mul_spec (x := ctx.paths.len) (y := 561#usize) (by scalar_tac))
  intro calls hc
  rw [hc,len,Nat.mul_comm]
  rfl

private theorem lanes (strips offset : Usize) {g : Shape} (b : Bounds g)
    (stripsEq : strips.val = 3*g.groups) (offsetEq : offset.val = 6-g.highLog)
    (width : 3*g.groups * 2^(6-g.highLog) = g.lanes) :
    (strips <<< offset) ⦃ w => w.val = g.lanes ⦄ := by
  have legal : offset.val < System.Platform.numBits := by cases System.Platform.numBits_eq <;> omega
  have room : g.lanes < Usize.size := by
    have := b.lanes.2
    rw [Usize.size,Usize.numBits,UScalarTy.Usize_numBits_eq]
    cases System.Platform.numBits_eq <;> simp [*] <;> omega
  apply spec_mono (Usize.ShiftLeft_spec strips offset legal)
  intro w hw
  rw [hw.1,Nat.shiftLeft_eq,stripsEq,offsetEq,width]
  exact Nat.mod_eq_of_lt room

theorem getters_exact {i : Input} {ctx : RustInstance.Instance}
    (formed : NativeInstance.Matches ctx i) :
    ∃ g calls log block groups high,
      shapeOf ctx = ok g ∧ getters.active ctx = ok calls ∧ getters.log ctx = ok log ∧
      getters.block_log ctx = ok block ∧ getters.groups ctx = ok groups ∧
      getters.high_log ctx = ok high ∧
      calls.val = 561 * i.s.signers.card ∧
      log.val = (shape i.s.signers.card).logCalls ∧
      block.val = (shape i.s.signers.card).blockLog ∧
      groups.val = (shape i.s.signers.card).groups ∧
      high.val = (shape i.s.signers.card).highLog ∧
      g.mu.val = (shape i.s.signers.card).mu ∧
      g.n_lanes.val = (shape i.s.signers.card).lanes := by
  have n := supported i
  have b := bounds n
  obtain ⟨calls,hc,ac⟩ := TapeBufferReader.found (active formed)
  obtain ⟨p,y,np,iy,_,hy⟩ := rounded_log calls (by omega) (by omega)
  let log := core.cmp.impls.OrdUsize.max (UScalar.cast .Usize y) 10#usize
  have call : RustLayout.engine.call_log calls = ok log := by
    simp only [RustLayout.engine.call_log,np,iy,bind_ok,lift,log]
  have hl : getters.log ctx = ok log := by
    change (Aeneas.Std.bind (getters.active ctx) RustLayout.engine.call_log) = _
    rw [hc,bind_ok,call]
  have al : log.val = (shape i.s.signers.card).logCalls := by
    rw [floor_ten _,hy,ac]
    rfl
  have limits := b.callLog
  obtain ⟨diff,sub,hd⟩ := TapeBufferReader.found
    (Usize.sub_spec (x := log) (y := 4#usize) (by scalar_tac))
  let block := core.cmp.impls.OrdUsize.max diff 10#usize
  have hb : getters.block_log ctx = ok block := by
    change (do let l ← getters.log ctx
               let j ← l - 4#usize
               ok (core.cmp.impls.OrdUsize.max j 10#usize)) = _
    simp [hl,sub,block]
  have ab : block.val = (shape i.s.signers.card).blockLog := by
    rw [floor_ten _,hd.1,al]
    rfl
  obtain ⟨stride,pow2,hpow⟩ := TapeBufferReader.found
    (ReaderGeometry.shift block (ab ▸ b.block.2))
  have nz : stride.val ≠ 0 := by rw [hpow]; exact Nat.ne_of_gt (Nat.two_pow_pos _)
  obtain ⟨groups,divide,ag⟩ := TapeBufferReader.found
    (core.num.Usize.div_ceil.spec calls stride nz)
  have hg : getters.groups ctx = ok groups := by
    change (do let n ← getters.active ctx
               let m ← getters.block_log ctx
               let s ← 1#usize <<< m
               core.num.Usize.div_ceil n s) = _
    simp [hc,hb,pow2,divide]
  have ng : groups.val = (shape i.s.signers.card).groups := by
    rw [ag,Nat.ceilDiv_eq_add_pred_div,hpow,ac,ab]
    rfl
  have grange := b.groups
  obtain ⟨strips,mult,hm⟩ := TapeBufferReader.found
    (Usize.mul_spec (x := 3#usize) (y := groups) (by scalar_tac))
  have stripsEq : strips.val = 3*(shape i.s.signers.card).groups := by rw [hm,ng]; rfl
  obtain ⟨q,z,nq,iz,_,hz⟩ := rounded_log strips (by omega) (by omega)
  let high := UScalar.cast .Usize z
  have hh : getters.high_log ctx = ok high := by
    change (do let a ← getters.groups ctx
               let s ← 3#usize * a
               let r ← RustLayout.core.num.Usize.next_power_of_two s
               let w ← RustLayout.core.num.Usize.ilog2 r
               ok (UScalar.cast .Usize w)) = _
    simp [hg,mult,nq,iz,high]
  have ah : high.val = (shape i.s.signers.card).highLog := by rw [hz,stripsEq]; rfl
  have small := b.high
  have limited := b.block.2
  obtain ⟨base,add,a₁⟩ := TapeBufferReader.found
    (Usize.add_spec (x := block) (y := 6#usize) (by scalar_tac))
  obtain ⟨mu,second,a₂⟩ := TapeBufferReader.found
    (Usize.add_spec (x := base) (y := high) (by scalar_tac))
  have muEq : mu.val = (shape i.s.signers.card).mu := by rw [a₂,a₁,ab,ah]; rfl
  obtain ⟨offset,minus,off⟩ := TapeBufferReader.found
    (Usize.sub_spec (x := 6#usize) (y := high) (by scalar_tac))
  have dist : offset.val = 6-(shape i.s.signers.card).highLog := by rw [off.1,ah]; rfl
  obtain ⟨w,shifted,wEq⟩ := TapeBufferReader.found (lanes strips offset b stripsEq dist rfl)
  have direct : RustLayout.stack_shape calls = ok ⟨mu,w⟩ := by
    dsimp only [block] at pow2 add
    dsimp only [high] at second minus
    simp only [RustLayout.stack_shape,call,sub,bind_ok,lift,pow2,
      divide,mult,nq,iz,add,second,RustLayout.verifier.INITIAL_FOLDING_FACTOR,
      minus,shifted]
  have result : getters.shape ctx = ok ⟨mu,w⟩ := by
    change (Aeneas.Std.bind (getters.active ctx) RustLayout.stack_shape) = _
    rw [hc,bind_ok,direct]
  exact ⟨⟨mu,w⟩,calls,log,block,groups,high,
    by simp [shapeOf,result],hc,hl,hb,hg,hh,ac,al,ab,ng,ah,muEq,wEq⟩


/-- Direct equality of the machine words in the two passes. -/
theorem same_shape {i : Input} {ctx : RustInstance.Instance}
    (formed : NativeInstance.Matches ctx i) :
    ∃ g log block groups high, shapeOf ctx = ok g ∧ getters.log ctx = ok log ∧
      getters.block_log ctx = ok block ∧ getters.groups ctx = ok groups ∧
      getters.high_log ctx = ok high ∧
      RustGeometry.shape ctx.paths.len = ok (some (log,block,groups,high,g.mu,g.n_lanes)) := by
  obtain ⟨g,_,l,b,n,h,shapeEq,_,ll,bb,nn,hh,_,hl,hb,hn,hh',hm,hw⟩ := getters_exact formed
  obtain ⟨_,read,⟨a,c,d,e,m,w⟩,rfl,exactShape⟩ := TapeBufferReader.found (from_instance formed)
  refine ⟨g,l,b,n,h,shapeEq,ll,bb,nn,hh,?_⟩
  rw [← exactShape] at hl hb hn hh' hm hw
  rw [UScalar.eq_of_val_eq hl,UScalar.eq_of_val_eq hb,UScalar.eq_of_val_eq hn,
    UScalar.eq_of_val_eq hh',UScalar.eq_of_val_eq hm,UScalar.eq_of_val_eq hw]
  exact read

end Compact.Portable.NativeExit.Layout
