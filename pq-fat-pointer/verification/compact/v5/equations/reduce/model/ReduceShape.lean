module
public import NativeOpeningLaw
public import Coeff.Agreement

/-!
The signer count of a constructed instance is sufficient to bound the flat
packing layout. The extracted shape reader and coefficient checker share these
bounds. The adapter which supplies individual HashLayout callbacks is separate.
-/
@[expose] public section
namespace Compact.Portable.NativeExit.Layout
open Aeneas Aeneas.Std Result WP RustPilot FlatSpec FlatProtocol
set_option maxHeartbeats 1200000

theorem supported (i : Input) : 1 ≤ i.s.signers.card ∧ i.s.signers.card ≤ 1024 := by
  have h : i.s.signers.card ≤ i.s.seats.val := by simpa using Finset.card_le_univ i.s.signers
  exact ⟨Finset.card_pos.mpr i.admissible.signers_nonempty, h.trans i.admissible.size.2⟩

/-- The path count is the actual instance vector length, not an unchecked
    caller-supplied copy of the signer count. -/
theorem from_instance {ctx : RustInstance.Instance} {i : Input}
    (h : NativeInstance.Matches ctx i) :
    RustGeometry.shape ctx.paths.len ⦃ out =>
      ∃ v, out = some v ∧ ReaderGeometry.unpack v = shape i.s.signers.card ⦄ := by
  apply spec_mono (ReaderGeometry.shape_exact ctx.paths.len)
  intro out hs
  have n : ctx.paths.len.val = i.s.signers.card := h.count
  rw [n,ReaderGeometry.expected,ite_eq_left (supported i)] at hs
  exact Option.map_eq_some_iff.mp hs

structure Bounds (g : Shape) : Prop where
  callLog : 10 ≤ g.logCalls ∧ g.logCalls ≤ 20
  block : 10 ≤ g.blockLog ∧ g.blockLog ≤ 16
  groups : 1 ≤ g.groups ∧ g.groups ≤ 16
  high : g.highLog ≤ 6
  mu : 18 ≤ g.mu ∧ g.mu ≤ 30
  lanes : 1 ≤ g.lanes ∧ g.lanes ≤ 64
  pivot : g.blockLog ≤ g.logCalls
  suffix : g.logCalls - g.blockLog ≤ 4
  partition : g.groups ≤ 2^(g.logCalls - g.blockLog)
  room : 3*g.groups ≤ 2^g.highLog
  width : 6 + g.blockLog + g.highLog = g.mu

theorem bounds {k : Nat} (hk : 1 ≤ k ∧ k ≤ 1024) : Bounds (shape k) := by
  obtain ⟨logMin,bcap,gmin,gmax,hmax,_⟩ := ReaderGeometry.bounds k hk.1 hk.2
  obtain ⟨mu,lanes⟩ := ReaderLevel.signer_bounds k hk.1 hk.2
  have b : (shape k).blockLog = max 10 ((shape k).logCalls - 4) := rfl
  have small : (shape k).blockLog ≤ (shape k).logCalls := by omega
  refine ⟨⟨logMin,by omega⟩,⟨by omega,bcap⟩,⟨gmin,gmax⟩,hmax,mu,lanes,small,by omega,?_,?_,?_⟩
  · have n : 561*k-1 ≠ 0 := by omega
    have covered := (Nat.log2_lt n).mp (show (561*k-1).log2 < (shape k).logCalls from
      Nat.lt_of_succ_le (Nat.le_max_right _ _))
    have pos := Nat.two_pow_pos (shape k).blockLog
    change (561*k + 2^(shape k).blockLog - 1) / 2^(shape k).blockLog ≤ _
    apply Nat.le_of_lt_succ
    apply (Nat.div_lt_iff_lt_mul (Nat.two_pow_pos _)).mpr
    rw [Nat.succ_mul (2^((shape k).logCalls - (shape k).blockLog)),←pow_add,Nat.sub_add_cancel small]
    omega
  · have n : 3*(shape k).groups-1 ≠ 0 := by omega
    have covered := (Nat.log2_lt n).mp (show (3*(shape k).groups-1).log2 <
      (shape k).highLog from Nat.lt_succ_self _)
    omega
  · rw [Nat.add_comm 6]
    rfl

/-- The first six coordinates, the two word coordinates, and the active
    block fit before the equality-table suffix. Neither shift loses a bit. -/
theorem geometry {g : Shape} (b : Bounds g) {n : Nat} {groups block height : Usize}
    (point : n = 8 + g.logCalls) (count : groups.val = g.groups)
    (start : block.val = g.blockLog) (high : height.val = g.highLog) :
    RustCoefficientInput.Geometry n groups block height := by
  have cap : 30 ≤ Usize.max := by scalar_tac
  have bits : 32 ≤ System.Platform.numBits := by cases System.Platform.numBits_eq <;> omega
  obtain ⟨_,⟨_,size⟩,⟨active,_⟩,top,_,_,pivot,suffix,part,room,_⟩ := b
  constructor
  · omega
  · omega
  · omega
  · rw [point,start,count,Nat.add_sub_add_left]
    exact part
  · omega
  · rw [UScalarTy.Usize_numBits_eq]
    omega
  · rw [count,high]
    exact room

end Compact.Portable.NativeExit.Layout
