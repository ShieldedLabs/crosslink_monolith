module
public import FlatProtocol
public import RustGeometry

/-!
Arithmetic at the start of the version 5 reader. The input is an arbitrary
machine word. Only supported counts reach the multiplication and shifts.
The extracted Rust module supplies all six fields of the independent Shape.
The surrounding native transcript and query table have separate obligations.
-/
@[expose] public section
namespace Compact.Portable.ReaderGeometry
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP
open FlatProtocol
set_option maxHeartbeats 1000000

/-- Order of the tuple returned by the translated production function. -/
def unpack (v : Usize × Usize × Usize × Usize × Usize × Usize) : Shape :=
  let (l, b, g, h, m, w) := v
  ⟨l.val, b.val, g.val, h.val, m.val, w.val⟩

def expected (n : Nat) : Option Shape :=
  if 1 ≤ n ∧ n ≤ 1024 then some (shape n) else none

private theorem leading (x : Usize) (pos : x.val ≠ 0) :
    (core.num.Usize.leading_zeros x).val =
      System.Platform.numBits - x.val.log2 - 1 := by
  have nz : x.bv ≠ 0 := by
    intro eq
    apply pos
    simp [UScalar.val,eq]
  have bound : System.Platform.numBits < 2^32 := by
    cases System.Platform.numBits_eq <;> omega
  change (BitVec.ofNat 32 (Aeneas.Std.BitVec.leadingZeros x.bv)).toNat = _
  rw [BitVec.toNat_ofNat, Aeneas.Std.BitVec.leadingZeros, ite_eq_right nz,
    UScalar.bv_toNat, ← Nat.log2_eq_log_two]
  exact Nat.mod_eq_of_lt (by omega)

/-- Leading zero count gives exactly the original ilog2 formula. In
    particular, no logarithm of zero is needed by either call site. -/
theorem ceil_log (x : Usize) (lo : 2 ≤ x.val) :
    RustGeometry.ceil_log x ⦃ z => z.val = (x.val - 1).log2 + 1 ⦄ := by
  unfold RustGeometry.ceil_log
  step as ⟨w, hw⟩
  have nz : w.val ≠ 0 := by omega
  have len : w.val.log2 < System.Platform.numBits :=
    (Nat.log2_lt nz).mpr w.hBounds
  have width : core.num.Usize.BITS.val = System.Platform.numBits := by
    simp [core.num.Usize.BITS]
  have hz := leading w nz
  simp only [lift,bind_ok]
  apply spec_bind (U32.sub_spec (x := core.num.Usize.BITS)
    (y := core.num.Usize.leading_zeros w) (by omega))
  intro r hr
  rw [spec_ok,U32.cast_Usize_val_eq,hr.1,width,hz,← hw]
  omega

private theorem minimum (x : Usize) :
    RustGeometry.at_least_ten x ⦃ y => y.val = max 10 x.val ⦄ := by
  unfold RustGeometry.at_least_ten
  split
  · have h : x.val < 10 := by scalar_tac
    rw [spec_ok,Nat.max_eq_left (by omega)]
    rfl
  · have h : 10 ≤ x.val := by scalar_tac
    rw [spec_ok,Nat.max_eq_right h]

/-- Both left shifts produce the mathematical power, with neither a
    bad shift count nor high bits discarded by a truncated machine word. -/
theorem shift (e : Usize) (le : e.val ≤ 16) :
    (1#usize <<< e) ⦃ y => y.val = 2^e.val ⦄ := by
  have small : e.val < System.Platform.numBits := by
    cases System.Platform.numBits_eq <;> omega
  have fits : 2^e.val < Usize.size := by
    rw [Usize.size,Usize.numBits,UScalarTy.Usize_numBits_eq]
    exact Nat.pow_lt_pow_right (by decide) small
  apply spec_mono (Usize.ShiftLeft_spec 1#usize e small)
  intro z hz
  rw [hz.1,Nat.shiftLeft_eq]
  change 1 * 2^e.val % Usize.size = _
  rw [Nat.one_mul,Nat.mod_eq_of_lt fits]

/-- The first logarithm controls the block scale. Even after ceiling
    division, at most sixteen groups, or forty-eight strips, are live. -/
theorem bounds (n : Nat) (lo : 1 ≤ n) (hi : n ≤ 1024) :
    let g := shape n
    10 ≤ g.logCalls ∧ g.blockLog ≤ 16 ∧ 1 ≤ g.groups ∧ g.groups ≤ 16 ∧
      g.highLog ≤ 6 ∧ g.lanes ≤ 64 := by
  let l := max 10 ((561*n-1).log2+1)
  let b := max 10 (l-4)
  let g := (561*n + 2^b - 1)/2^b
  let h := (3*g-1).log2+1
  have nz : 561*n-1 ≠ 0 := by omega
  have logcap : (561*n-1).log2 < 20 := (Nat.log2_lt nz).mpr (by omega)
  have cover := (Nat.log2_lt nz).mp (show (561*n-1).log2 < b+4 by unfold b l; omega)
  rw [pow_add] at cover
  have pos := Nat.two_pow_pos b
  have one : 1 ≤ g := (Nat.le_div_iff_mul_le pos).mpr (by omega)
  have cap : g < 17 := (Nat.div_lt_iff_lt_mul pos).mpr (by omega)
  have nz' : 3*g-1 ≠ 0 := by omega
  have top := (Nat.log2_lt (k := 6) nz').mpr (by omega)
  have high : h ≤ 6 := by unfold h; omega
  have span : 3*g ≤ 2^h := by
    have := (Nat.log2_lt nz').mp (show (3*g-1).log2 < h by unfold h; omega)
    omega
  change 10 ≤ l ∧ b ≤ 16 ∧ 1 ≤ g ∧ g ≤ 16 ∧ h ≤ 6 ∧ 3*g * 2^(6-h) ≤ 64
  refine ⟨by unfold l; omega, by unfold b l; omega, one, by omega, high, ?_⟩
  apply Nat.le_trans (Nat.mul_le_mul_right _ span)
  rw [← pow_add,Nat.add_sub_of_le high]
  decide

/-- Total machine-level correspondence for every input, with ordinary
    rejection on zero and on every count larger than 1024. -/
theorem shape_exact (n : Usize) :
    RustGeometry.shape n ⦃ out => out.map unpack = expected n.val ⦄ := by
  unfold RustGeometry.shape RustGeometry.CALLS_PER_SIGNER
  split
  · have bad : ¬ (1 ≤ n.val ∧ n.val ≤ 1024) := by scalar_tac
    simp [expected,bad]
  split
  · have bad : ¬ (1 ≤ n.val ∧ n.val ≤ 1024) := by scalar_tac
    simp [expected,bad]
  have okCount : 1 ≤ n.val ∧ n.val ≤ 1024 := by scalar_tac
  obtain ⟨lmin,bcap,gmin,gcap,hcap,wcap⟩ := bounds n.val okCount.1 okCount.2
  rw [expected,ite_eq_left okCount]
  step as ⟨calls, hc⟩
  apply spec_bind (ceil_log calls (by omega))
  intro raw exactRaw
  apply spec_bind (minimum raw)
  intro log hlog
  have logEq : log.val = (shape n.val).logCalls := by rw [hlog,exactRaw,hc]; rfl
  step as ⟨offset, hoff⟩
  apply spec_bind (minimum offset)
  intro block hb
  have blockEq : block.val = (shape n.val).blockLog := by rw [hb,hoff,logEq]; rfl
  apply spec_bind (shift block (by omega))
  intro stepSize exactStep
  have nonzero : stepSize.val ≠ 0 := by rw [exactStep]; exact Nat.ne_of_gt (Nat.two_pow_pos _)
  apply spec_bind (core.num.Usize.div_ceil.spec calls stepSize nonzero)
  intro groups hg
  have groupEq : groups.val = (shape n.val).groups := by
    rw [hg,Nat.ceilDiv_eq_add_pred_div,hc,exactStep,blockEq]
    rfl
  step as ⟨strips,hs⟩
  apply spec_bind (ceil_log strips (by omega))
  intro high hh
  have highEq : high.val = (shape n.val).highLog := by rw [hh,hs,groupEq]; rfl
  step as ⟨middle,hm⟩
  step as ⟨mu,hmu⟩
  have muEq : mu.val = (shape n.val).mu := by rw [hmu,hm,blockEq,highEq]; rfl
  step as ⟨distance,hd⟩
  apply spec_bind (shift distance (by omega))
  intro factor hf
  have widthEq : strips.val * factor.val = (shape n.val).lanes := by
    rw [hs,groupEq,hf,hd,highEq]
    rfl
  apply spec_bind (Usize.mul_spec (x := strips) (y := factor) (by rw [widthEq]; scalar_tac))
  intro width hw
  simp only [spec_ok,Option.map_some,unpack,logEq,blockEq,groupEq,highEq,muEq,hw,widthEq]

end Compact.Portable.ReaderGeometry
