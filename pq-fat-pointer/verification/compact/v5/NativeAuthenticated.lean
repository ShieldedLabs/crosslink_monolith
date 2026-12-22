module
public import NativeOpen
public import NativeWidth
public import NativeDeliver
public import NativeWalk

/-! Use the extracted native reader in the modeled v5.rs adapter. The
    adapter forwards failure and discards returned rows, exactly as the
    phase call site does. The transcript retains the ordered path vector.
    No independent Merkle callback premise remains. -/
@[expose] public section
namespace Compact.Portable.ReaderOpening
open Aeneas Aeneas.Std Result WP RustPilot ReaderNonce ReaderTranscript
open FlatSpec FlatProtocol RustNonce NativeHandoff
set_option maxHeartbeats 1500000
set_option maxRecDepth 2200

variable {E : Type}

def hooks (error : TranscriptVerifierError → E) (geometry : RustGeometry.PositionError → E) :
    Hooks E where
  error := error
  geometry := geometry
  «open» t root d qs w p := do
    let (status,u) ← transcript.Transcript.merkle t root d qs.deref w p
    match status with
    | .Err e => ok (.Err (error e),u)
    | .Ok _ => ok (.Ok (),u)

theorem authenticates (error : TranscriptVerifierError → E)
    (geometry : RustGeometry.PositionError → E) (tail : Bytes) (k : Nat)
    (lo : 1 ≤ k) (hi : k ≤ 1024) :
    NativeOuter.Authenticates (hooks error geometry) tail (shape k) := by
  intro v member root d w p hd length pad left t c qs atState _ slot count inside
  have order : ReaderLeaves.keys qs.deref.val = PositionLoop.indices qs := by
    rw [alloc.vec.Vec.deref,Slice.from_val]
    rfl
  have size : (PositionLoop.indices qs).length = v.count := by simp [PositionLoop.indices,count]
  have nonempty : PositionLoop.indices qs ≠ [] := by
    have pos := (PositionRoute.level_bounds _ (ReaderLevel.signer_bounds k lo hi).1.2
      v member).2.2.1
    intro eq
    rw [eq,List.length_nil] at size
    omega
  have room : t.read.openings.val.length < Usize.max := by omega
  rw [← width_eq _ _ member] at pad
  have digest : NativePhase.digest root = rootBytes root := by
    simp [NativePhase.digest,rootBytes,bytes,Array.val_to_slice]
  rw [digest]
  obtain ⟨⟨status,u⟩,run,h⟩ := found (native k lo hi v member t atState.state.count room root d w p
    hd length pad qs.deref _ order size inside)
  simp only [hooks,run,bind_ok,uncurry_apply_pair]
  cases status with
  | Err e =>
    rw [spec_ok]
    exact failed (root := root) (u := u) atState nonempty inside e h
  | Ok rows =>
    rw [spec_ok]
    exact accepted (root := root) (rs := rows) k lo hi member atState slot nonempty inside h

/-- On arbitrary suffixes, the checked reader rejects or returns the
    precise independently reconstructed scalar and opening stores. Its
    initial domain digest and modeled external hashes remain explicit. -/
theorem first_corresponds (error : TranscriptVerifierError → E)
    (geometry : RustGeometry.PositionError → E) (bad : E) (iv : Root)
    (ivEq : rootBytes iv = Hash.domain marker) (n : Usize) (seed : Root) (p : Slice U8) :
    NativeSchedule.replay n seed p ⦃ es =>
      NativeWalk.first (hooks error geometry) bad iv n seed p ⦃ out =>
        Reads (ReadStore.represents ReadStore.capture (bytes p)) out es ⦄ ⦄ :=
  NativeWalk.first_corresponds (hooks error geometry) bad iv ivEq
    (fun k lo hi p => authenticates error geometry (bytes p) k lo hi) n seed p

end Compact.Portable.ReaderOpening
