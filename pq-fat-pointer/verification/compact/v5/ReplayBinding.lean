module
import all TapeBufferReader
public import RustBinding
public import CompositeKernel
public import FullParent

/-!
The native interface stores the exact suffix after a successful initial
walk, then builds an instance and solves the equations over that same suffix.
These proofs concern sequencing, copying and the final comparison. They
parameterize the walk, decoding, context, equality and arithmetic operations.
-/
@[expose] public section
namespace Compact.Portable.Binding
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatContract FlatProtocol
set_option maxHeartbeats 900000

variable {K T S C : Type} (ops : RustBinding.Replay K T S C)

/-- Equality of all submitted bytes determines the entire Aeneas slice. -/
theorem slice_eq {p q : Slice U8} (h : bytes p = bytes q) : p = q := by
  have recover (x : Slice U8) :
      (bytes x).map (fun b => (⟨b.toBitVec⟩ : U8)) = x.val := by
    simp [bytes,Function.comp_def]
  apply Slice.ext
  exact (recover p).symm.trans (h ▸ recover q)

/-- The Vec allocation is represented by the Aeneas logical vector. The
    theorem concerns the returned bytes, independently of reserved space. -/
theorem copied (s : Slice U8) :
    alloc.slice.Slice.to_vec core.clone.CloneU8 s ⦃ v => v.deref = s ⦄ := by
  apply spec_mono (alloc.slice.Slice.to_vec_spec _ _ (by intros; rfl))
  rintro v rfl
  apply Slice.ext
  rw [alloc.vec.Vec.deref,Slice.from_val]
  rfl

def retained (rel : TapeRelation T) : TapeRelation (RustBinding.Tape T) :=
  fun tail t events => bytes t.tail.deref = tail ∧ rel tail t.values events

/-- No assumption that a walk succeeds. Ordinary failure does not reach
    the copy. A successful walk stores its return value and the exact bytes. -/
theorem read (n : Usize) (seed : Root) (tail : Slice U8)
    (rel : TapeRelation T) (es : Option (List Event))
    (walk : ops.walk n seed tail ⦃ out => Reads (rel (bytes tail)) out es ⦄) :
    RustBinding.read ops n seed tail ⦃ out => Reads (retained rel (bytes tail)) out es ⦄ := by
  unfold RustBinding.read
  apply spec_bind walk
  rintro (_ | v) hw
  · exact (spec_ok _).mpr hw
  · obtain ⟨events,seen,mapped⟩ := hw
    apply spec_bind (copied _)
    intro t ht
    rw [spec_ok]
    exact ⟨events,seen,congrArg bytes ht,mapped⟩

/-- Successful comparison requires all three callbacks to return values.
    A panic or divergence cannot act as ordinary rejection. -/
def decision (st rows hints tail : Slice U8) (x : T) : Result Bool := do
  let statement ← ops.decode st
  match statement with
  | none => ok false
  | some s =>
    let input ← ops.«instance» s rows hints
    match input with
    | none => ok false
    | some ctx =>
      let answer ← ops.solve ctx tail
      match answer with
      | none => ok false
      | some z => ops.corecmpPartialEqInst.eq z x

theorem same_input (st rows hints tail : Slice U8) (t : RustBinding.Tape T)
    (h : bytes t.tail.deref = bytes tail) :
    RustBinding.equations ops st rows hints t = decision ops st rows hints tail t.values := by
  rw [← slice_eq h]
  rfl

/-- A correct first pass associates stored values to a particular event
    sequence for the given suffix. Source values need not literally contain
    the challenges or one event per hash. The second pass returns those
    same observations on success. -/
structure Contracts (rel : TapeRelation T) : Prop where
  walk (i : Input) (root : rosterDigest i.r = i.s.rosterRoot)
      (n : Usize) (seed : Root) (hn : n.val = i.s.signers.card)
      (hs : rootBytes seed = Hash.hash "flat/input" (Standard.contents (i.st,i.rows,i.hints))) :
    ops.walk n seed i.tail ⦃ out => Reads (rel (bytes i.tail)) out i.events ⦄
  build (i : Input) (root : rosterDigest i.r = i.s.rosterRoot) :
    ∃ s ctx, ops.decode i.st = ok (some s) ∧ ops.«instance» s i.rows i.hints = ok (some ctx) ∧
      ∀ t es, i.events = some es → rel (bytes i.tail) t es →
        ops.solve ctx i.tail ⦃ out =>
          out = some t ↔ Compact.equations i.s i.r (bytes i.hints) es = true ⦄
  compare (x y : T) : ops.corecmpPartialEqInst.eq x y ⦃ b => b = true ↔ x = y ⦄

def kernel : RustRoster.Kernel K (RustBinding.Tape T) where
  read := RustBinding.read ops
  equations := RustBinding.equations ops

variable {rel : TapeRelation T}

theorem laws (h : Contracts ops rel) : Laws (kernel ops) (retained rel) where
  reader i root n seed hn hs := read ops n seed _ rel _ (h.walk i root n seed hn hs)
  algebra i root t es hr ht := by
    obtain ⟨s,ctx,decode,make,solve⟩ := h.build i root
    change RustBinding.equations ops _ _ _ _ ⦃ _ => _ ⦄
    rw [same_input ops _ _ _ i.tail t ht.1]
    simp only [decision,decode,make,bind_ok]
    apply spec_bind (solve _ es hr ht.2)
    rintro (_ | x) ho
    · rw [spec_ok,Bool.eq_iff_iff,← ho]
      simp
    · apply spec_mono (h.compare x t.values)
      intro b hb
      rw [Bool.eq_iff_iff,hb,← ho,Option.some.injEq]

theorem agreement (h : Contracts ops rel) (c : Config) (r : Request) :
    run (kernel ops) c r = reference c r := Portable.agreement (laws ops h) c r

theorem children (h : Contracts ops rel) (v f : Usize) (args s p t q : Slice U8) :
    RustRoster.check_children (kernel ops) v f args s p t q ⦃ yes =>
      yes = true ↔ Pair.Relation (config v f args) ⟨bytes s,bytes t⟩ ⟨bytes p,bytes q⟩ ⦄ :=
  Pair.translated (laws ops h) v f args s p t q

end Compact.Portable.Binding
