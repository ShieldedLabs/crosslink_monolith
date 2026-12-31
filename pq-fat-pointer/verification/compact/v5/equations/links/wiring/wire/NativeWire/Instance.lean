module
import all PathContext
public import NativePlan.Control
public import NativeInstance
public import PathLink
public import LinksTape.Read
@[expose] public section
namespace NativeWire
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup FlatProtocol FlatSpec
open Compact.Portable RustPilot RustLinksTape
open RustEval.Window
noncomputable section
set_option maxRecDepth 2048

abbrev F := RustLinksTape.ops.F192
abbrev Point := Slice F
abbrev Ctx := RustInstance.Instance

def identity (ctx : Ctx) : Bytes := (PathWords.limbs ctx.key).flatMap (littleEndian 8)

theorem identity_ok (ctx : Ctx) (i : Input) (h : NativeInstance.Matches ctx i) :
    identity ctx = i.s.vote.identity.val := by
  rw [identity,h.key]
  have e : PathWords.digestWords i.s.vote.identity.val = PathReader.pieces 4 i.s.vote.identity.val := by
    simp only [PathWords.digestWords,PathReader.pieces,List.drop_drop]
  rw [e]
  exact PathReader.roundtrip _ _ i.s.vote.identity.property

def jobs (ctx : Ctx) : List NativePlan.Input :=
  (((PathVector.view ctx.paths).map PathReader.recover).zipIdx).map fun a =>
    ⟨identity ctx,a.1.1,a.1.2,a.2⟩

theorem jobs_ok (ctx : Ctx) (i : Input) (h : NativeInstance.Matches ctx i) :
    jobs ctx = NativePlan.inputs i.s i.r (bytes i.hints) := by
  simp only [jobs,h.ordered,identity_ok ctx i h,PathReader.inputs,PathLink.ranked,
    NativePlan.inputs,PathCount.seats,List.map_map,Function.comp_def]

theorem bound (i : Input) : i.s.signers.card ≤ 1024 := by
  have h := i.admissible.size.2
  exact (Finset.card_le_univ _).trans (by simpa using h)

theorem shape_bound (i : Input) : (shape i.s.signers.card).logCalls ≤ 20 := by
  have h := bound i
  change max 10 ((561*i.s.signers.card-1).log2+1) ≤ 20
  have hl : (561*i.s.signers.card-1).log2 < 20 :=
    by
      have lo := Finset.card_pos.mpr i.admissible.signers_nonempty
      by_contra! hbad
      have huge := (Nat.le_log2 (k := 20) (by omega : 561*i.s.signers.card-1 ≠ 0)).mp hbad
      omega
  omega
end
end NativeWire
