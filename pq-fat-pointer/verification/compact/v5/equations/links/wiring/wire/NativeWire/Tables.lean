module
public import NativeWire.Instance
@[expose] public section
namespace NativeWire
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup FlatProtocol FlatSpec
open Compact.Portable RustPilot RustLinksTape
open RustEval.Window
open RustPackDot (value)
noncomputable section
set_option maxRecDepth 2048

abbrev Prepared := List E × List E
def lowPart (p : Point) : Point :=
  Slice.from (p.val.take 10) (le_trans (List.length_take_le _ _) (by scalar_tac))
def highPart (p : Point) : Point :=
  Slice.from (p.val.drop 10) (by rw [List.length_drop];exact le_trans (Nat.sub_le ..) p.property)

def prepare (p : Point) : Result Prepared := do
  let low ← ops.eq_table_checked (lowPart p)
  let high ← ops.eq_table_checked (highPart p)
  ok (low.val.map RustWide.toE,high.val.map RustWide.toE)

def expected (xs : List E) : Prepared := (weights (xs.take 10),weights (xs.drop 10))
def point (p : Point) := p.val.map value
def elems (p : Point) := (point p).map ofScalar

theorem prepare_ok (p : Point) (h : p.val.length ≤ 20) :
    prepare p = ok (expected (elems p)) := by
  have small : 20 < System.Platform.numBits := by cases System.Platform.numBits_eq <;> omega
  have hlo : (lowPart p).val.length < System.Platform.numBits := by
    rw [lowPart,Slice.from_val,List.length_take];omega
  have hhi : (highPart p).val.length < System.Platform.numBits := by
    rw [highPart,Slice.from_val,List.length_drop];omega
  obtain ⟨lo,hl,leq⟩ := RustYmm.of_spec (RustEqChecked.checked _ hlo)
  obtain ⟨hi,hh,heq⟩ := RustYmm.of_spec (RustEqChecked.checked _ hhi)
  have pv : elems p = p.val.map RustWide.toE := by
    simp [elems,point,List.map_map,Function.comp_def,value,ofScalar_scalar]
  simp only [prepare,ops.eq_table_checked,hl,hh,bind_ok,leq,heq,pv,expected]
  simp only [
    lowPart,highPart,Slice.from_val,List.map_take,List.map_drop]

def tile (m : Backend) (a : Prepared) (s n : Nat) :=
  let hi := a.2[s/1024]?.getD zero
  chunks m (fun _ => hi) (fun i => a.1[s%1024+(i-s)]?.getD zero) s (width s n)

def read (m : Backend) (a : Prepared) (s n : Nat) : Result (List E) :=
  if n = 0 then ok [] else do
    let here ← tile m a s n
    let rest ← read m a (s+width s n) (n-width s n)
    ok (here ++ rest)
termination_by n
decreasing_by unfold width;omega

theorem read_ok (m : Backend) (xs : List E) (s n : Nat) :
    read m (expected xs) s n = window m xs s n := by
  rw [read,window]
  split
  · rfl
  · rw [read_ok m xs (s+width s n) (n-width s n)];rfl
termination_by n
decreasing_by unfold width;omega
end
end NativeWire
