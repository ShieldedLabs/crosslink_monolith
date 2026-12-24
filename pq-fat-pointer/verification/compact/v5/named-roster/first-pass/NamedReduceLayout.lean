module
import all Legacy.TapeBufferReader
public import NamedWorkerBridge
public import Legacy.RustLayout.Getters

@[expose] public section
namespace NamedRoster.Reduction
open Aeneas Aeneas.Std Result WP
open HistoricalProtocol
open HistoricalCompact.Portable.NativeExit.Layout
open HistoricalCompact.Portable.NativeExit.Layout (Bounds rounded_log floor_ten)
open HistoricalCompact.Portable
set_option maxHeartbeats 1900000
set_option maxRecDepth 2400

/-- Project only the metadata used by the layout getters. Each of their
    generated bodies depends on the number of paths, independently of
    the opaque path representation. -/
def layout (ctx : RustInstance.Instance) : RustLayout.Instance :=
  ⟨ctx.key, alloc.vec.Vec.from (ctx.paths.val.map Signer.erased) (by simp), ctx.seed⟩

def getters : RustLayout.HashLayout RustInstance.Instance :=
  let h := RustLayout.Instance.Insts.Rust_layoutHashLayout
  ⟨h.active ∘ layout,h.log ∘ layout,h.block_log ∘ layout,
    h.groups ∘ layout,h.high_log ∘ layout,h.shape ∘ layout⟩

def shapeOf (ctx : RustInstance.Instance) : Result RustReduceStack.ops.StackShape := do
  let g ← getters.shape ctx
  ok ⟨g.mu,g.n_lanes⟩

theorem paths_len (ctx : RustInstance.Instance) : (layout ctx).paths.len = ctx.paths.len := by
  apply UScalar.eq_of_val_eq
  simp [layout,alloc.vec.Vec.len,alloc.vec.Vec.from_val]

theorem active_body (ctx : RustInstance.Instance) :
    getters.active ctx = ctx.paths.len * RustLayout.wiring.CALLS := by
  change (show Result Usize from (layout ctx).paths.len * RustLayout.wiring.CALLS) = _
  rw [paths_len]

theorem active (ctx : RustInstance.Instance) (cap : ctx.paths.val.length ≤ 1024) :
    getters.active ctx ⦃ calls => calls.val = 561 * ctx.paths.val.length ⦄ := by
  rw [active_body,RustLayout.wiring.CALLS]
  apply spec_mono (Usize.mul_spec (x := ctx.paths.len) (y := 561#usize) (by scalar_tac))
  intro calls hc
  rw [hc,Nat.mul_comm]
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

theorem getters_exact (ctx : RustInstance.Instance)
    (count : 1 ≤ ctx.paths.val.length ∧ ctx.paths.val.length ≤ 1024) :
    ∃ g calls log block groups high,
      shapeOf ctx = ok g ∧ getters.active ctx = ok calls ∧ getters.log ctx = ok log ∧
      getters.block_log ctx = ok block ∧ getters.groups ctx = ok groups ∧
      getters.high_log ctx = ok high ∧
      calls.val = 561 * ctx.paths.val.length ∧
      log.val = (shape ctx.paths.val.length).logCalls ∧
      block.val = (shape ctx.paths.val.length).blockLog ∧
      groups.val = (shape ctx.paths.val.length).groups ∧
      high.val = (shape ctx.paths.val.length).highLog ∧
      g.mu.val = (shape ctx.paths.val.length).mu ∧
      g.n_lanes.val = (shape ctx.paths.val.length).lanes := by
  have b := HistoricalCompact.Portable.NativeExit.Layout.bounds count
  obtain ⟨calls,hc,ac⟩ := TapeBufferReader.found (active ctx count.2)
  obtain ⟨p,y,np,iy,_,hy⟩ := rounded_log calls (by omega) (by omega)
  let log := core.cmp.impls.OrdUsize.max (UScalar.cast .Usize y) 10#usize
  have call : RustLayout.engine.call_log calls = ok log := by
    simp only [RustLayout.engine.call_log,np,iy,bind_ok,lift,log]
  have hl : getters.log ctx = ok log := by
    change (Aeneas.Std.bind (getters.active ctx) RustLayout.engine.call_log) = _
    rw [hc,bind_ok,call]
  have al : log.val = (shape ctx.paths.val.length).logCalls := by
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
  have ab : block.val = (shape ctx.paths.val.length).blockLog := by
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
  have ng : groups.val = (shape ctx.paths.val.length).groups := by
    rw [ag,Nat.ceilDiv_eq_add_pred_div,hpow,ac,ab]
    rfl
  have grange := b.groups
  obtain ⟨strips,mult,hm⟩ := TapeBufferReader.found
    (Usize.mul_spec (x := 3#usize) (y := groups) (by scalar_tac))
  have stripsEq : strips.val = 3*(shape ctx.paths.val.length).groups := by rw [hm,ng]; rfl
  obtain ⟨q,z,nq,iz,_,hz⟩ := rounded_log strips (by omega) (by omega)
  let high := UScalar.cast .Usize z
  have hh : getters.high_log ctx = ok high := by
    change (do let a ← getters.groups ctx
               let s ← 3#usize * a
               let r ← RustLayout.core.num.Usize.next_power_of_two s
               let w ← RustLayout.core.num.Usize.ilog2 r
               ok (UScalar.cast .Usize w)) = _
    simp [hg,mult,nq,iz,high]
  have ah : high.val = (shape ctx.paths.val.length).highLog := by rw [hz,stripsEq]; rfl
  have small := b.high
  have limited := b.block.2
  obtain ⟨base,add,a₁⟩ := TapeBufferReader.found
    (Usize.add_spec (x := block) (y := 6#usize) (by scalar_tac))
  obtain ⟨mu,second,a₂⟩ := TapeBufferReader.found
    (Usize.add_spec (x := base) (y := high) (by scalar_tac))
  have muEq : mu.val = (shape ctx.paths.val.length).mu := by rw [a₂,a₁,ab,ah]; rfl
  obtain ⟨offset,minus,off⟩ := TapeBufferReader.found
    (Usize.sub_spec (x := 6#usize) (y := high) (by scalar_tac))
  have dist : offset.val = 6-(shape ctx.paths.val.length).highLog := by rw [off.1,ah]; rfl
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


end NamedRoster.Reduction
