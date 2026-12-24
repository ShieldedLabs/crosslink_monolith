module
public import NamedDriver
public import RustBinding

@[expose] public section
namespace NamedRoster.Tape
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open Compact.Portable.Standard (rootBytes Root)

structure Passes (S C V : Type) where
  walk : Nat → Bytes → Bytes → Option V
  decode : Bytes → Option S
  build : S → Bytes → Bytes → Option C
  solve : C → Bytes → Option V
  equal : V → V → Bool

def backend {S C V : Type} (p : Passes S C V) : Driver.Backend (V × Bytes) where
  read n seed tail := (p.walk n seed tail).map (·, tail)
  equations statement rows hints tape :=
    match p.decode statement >>= fun s => p.build s rows hints >>= fun c => p.solve c tape.2 with
    | none => false
    | some values => p.equal values tape.1

structure Correspondence {K T N I S C V : Type} (r : RustBinding.Replay K T N I)
    (p : Passes S C V) where
  values : T → V
  statement : N → S
  context : I → C
  walk (n : Usize) (seed : Root) (tail : Slice U8) :
    r.walk n seed tail ⦃ out => out.map values = p.walk n.val (rootBytes seed) (bytes tail) ⦄
  decode (raw : Slice U8) :
    r.decode raw ⦃ out => out.map statement = p.decode (bytes raw) ⦄
  build (s : N) (rows hints : Slice U8) :
    r.«instance» s rows hints ⦃ out => out.map context = p.build (statement s) (bytes rows) (bytes hints) ⦄
  solve (ctx : I) (tail : Slice U8) :
    r.solve ctx tail ⦃ out => out.map values = p.solve (context ctx) (bytes tail) ⦄
  compare (a b : T) : r.corecmpPartialEqInst.eq a b ⦃ out => out = p.equal (values a) (values b) ⦄

def native {K T N I : Type} (r : RustBinding.Replay K T N I) : RustRoster.Kernel K (RustBinding.Tape T) where
  read := RustBinding.read r
  equations := RustBinding.equations r

private theorem copied (tail : Slice U8) :
    alloc.slice.Slice.to_vec core.clone.CloneU8 tail ⦃ out => out.deref = tail ⦄ := by
  apply spec_mono (alloc.slice.Slice.to_vec_spec _ _ (by intros; rfl))
  rintro v rfl
  apply Slice.ext
  rw [alloc.vec.Vec.deref, Slice.from_val]
  rfl

/-- The extracted controller retains the exact submitted suffix and uses it
    on both passes. The contracts describe the native calculations at the
    five callback boundaries. -/
def agrees {K T N I S C V : Type} {r : RustBinding.Replay K T N I}
    {p : Passes S C V} (corresponds : Correspondence r p) :
    Driver.BackendAgrees (native r) (backend p) where
  mapTape tape := (corresponds.values tape.values, bytes tape.tail.deref)
  read n seed tail := by
    unfold native RustBinding.read backend
    apply spec_bind (corresponds.walk n seed tail)
    intro out eq
    cases out with
    | none => simp [spec_ok, ← eq]
    | some values =>
      apply spec_bind (copied tail)
      intro vec same
      simp [spec_ok, same, ← eq]
  equations statement rows hints tape := by
    unfold native RustBinding.equations backend
    apply spec_bind (corresponds.decode statement)
    intro s decoded
    cases s with
    | none => simp [spec_ok, ← decoded]
    | some s =>
      apply spec_bind (corresponds.build s rows hints)
      intro ctx built
      cases ctx with
      | none => simp [spec_ok, ← decoded, ← built]
      | some ctx =>
        apply spec_bind (corresponds.solve ctx tape.tail.deref)
        intro v solved
        cases v with
        | none => simp [spec_ok, ← decoded, ← built, ← solved]
        | some v =>
          simpa [← decoded, ← built, ← solved] using corresponds.compare v tape.values

/-- Acceptance and rejection at the caller-pinned portable entry coincide
    with the byte specification when the concrete callbacks agree. -/
theorem verify_for {K T N I S C V : Type} {r : RustBinding.Replay K T N I}
    {p : Passes S C V} (corresponds : Correspondence r p) (version profile : Usize)
    (params expected : Slice U8) (pin : Bool) (statement packet : Slice U8) :
    RustRoster.verify_for (native r) version profile params expected pin statement packet ⦃ out =>
      out = Driver.verifyFor (backend p) version.val profile.val (bytes params) (bytes expected)
        pin (bytes statement) (bytes packet) ⦄ :=
  Driver.verify_for_checked (agrees corresponds) version profile params expected pin statement packet

end NamedRoster.Tape
