module
import all TapeBufferReader
public import NativeExit
public import WhirStructural

/-!
The remaining reduction obligation is on precisely the inputs which
reached it. A checked opening includes the actual joined unread slice
and the buffered sponge after the prefix, as well as the target and the
callable basis. Early rejection is matched before any WHIR operation.
-/
@[expose] public section
namespace Compact.Portable.NativeExit
open Aeneas Aeneas.Std Result WP RustPilot ScalarBridge
open FlatSpec FlatProtocol FlatProtocol.Algebra
set_option maxHeartbeats 1500000
set_option maxRecDepth 2100

def Applies (b : Basis) (mu : Nat) (basis : Weight) : Prop :=
  ∀ p : Slice E, p.val.length = mu →
    b p ⦃ x => scalar x = basis (p.val.map scalar) ⦄

/-- Physical position at the exact first WHIR event. The root is the
    digest read before the OOD sample. No path bytes have been read. -/
structure Opening (k : Nat) (seed raw root : Bytes) (earlier : List Event)
    (o : Stage) (basis : Weight) : Prop where
  mu : o.shape.mu.val = (shape k).mu
  lanes : o.shape.n_lanes.val = (shape k).lanes
  digest : rootBytes o.root = root
  checked : o.transcript.checked = true
  cursor : ∃ b d, (TapeOod.opening (shape k).mu).run (WhirTape.cursor k seed raw) = some (root,b) ∧
    (TapeSchedule.body (shape k)).run b = some ((),d) ∧ earlier = d.events.reverse ∧
    ReaderNonce.Window o.transcript d
  counter : o.transcript.path_bytes.val = 0
  scalars : (ReadStore.view o.transcript.read).scalars = earlier.flatMap ReadStore.wordsOf
  paths : (ReadStore.view o.transcript.read).openings = []
  applies : Applies o.basis (shape k).mu basis

/-- No WHIR decision or equality of final outcomes is a premise. -/
def Reduction (i : Input) (ctx : RustInstance.Instance) (root : Bytes) (earlier es : List Event)
    (out : core.result.Result Stage RustExit.Error) : Prop :=
  match out with
  | .Err _ => (NativeReduce.beforeWhir i).run (earlier ++ es) = none
  | .Ok o => ∃ basis,
      (NativeReduce.beforeWhir i).run (earlier ++ es) = some ((scalar o.target,basis),es) ∧
      Opening i.s.signers.card (rootBytes ctx.seed) (bytes i.tail) root earlier o basis

def Reduce (r : RustExit.Reduce) : Prop :=
  ∀ i : Input, rosterDigest i.r = i.s.rosterRoot →
    ∀ ctx, NativeInstance.Matches ctx i → ∀ root earlier events,
    WhirTape.Plan i.s.signers.card (rootBytes ctx.seed) (bytes i.tail) root earlier events →
    ∀ d, rootBytes d = Hash.domain marker →
    r (instanceOf ctx) i.tail d ctx.seed ⦃ out => Reduction i ctx root earlier events out ⦄

def expected (first : Log) (test : Bool) : RustResult := if test then .Ok first else .Err ()

theorem ordinary (first : Log) (b : Bool) :
    NativeEquations.ordinary (expected first b) = if b then some first else none := by
  cases b <;> rfl

def Suffix (f : RustExit.Callbacks) : Prop :=
  ∀ k seed (raw : Bytes) root earlier events first, raw.length ≤ Usize.max →
    WhirTape.Plan k seed raw root earlier events →
    ReadStore.represents ReadStore.capture raw first (earlier ++ events) →
    ∀ o basis, Opening k seed raw root earlier o basis →
    check f o = ok (expected first
      (Compact.exhausted ((whir (shape k) (scalar o.target) basis).run events)))

/-- The equation callback over the original retained bytes returns an
    ordinary error or precisely the first-pass record. All hypotheses are
    finite, and none ask for a successful reduction on malformed input. -/
theorem reached (f : RustExit.Callbacks) (reduce : Reduce f.reduce) (suffix : Suffix f) :
    NativeReached.Law (pass f) := by
  intro i trusted ctx formed first es hr kept
  have scan := (NativeReduce.events i ctx formed).trans hr
  rw [formed.count] at scan
  obtain ⟨root,earlier,events,rfl,plan⟩ := WhirTape.plan scan
  rw [entry,NativeReduce.result]
  apply spec_bind iv
  intro d hd
  apply spec_bind (reduce i trusted ctx formed root earlier events plan d hd)
  intro result matchResult
  cases result with
  | Err e =>
    change (NativeReduce.beforeWhir i).run (earlier ++ events) = none at matchResult
    rw [after,spec_ok,matchResult]
    rfl
  | Ok o =>
    obtain ⟨basis,equality,opened⟩ := matchResult
    rw [after,suffix _ _ _ _ _ _ _ (by rw [bytes_length]; exact i.tail.length_ineq) plan kept o basis opened,spec_ok,ordinary,equality]

end Compact.Portable.NativeExit
