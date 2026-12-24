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

private theorem read_checked {K T N I V : Type} (r : RustBinding.Replay K T N I)
    (values : T → V) (n : Usize) (seed : Root) (tail : Slice U8) (expected : Option V)
    (first : r.walk n seed tail ⦃ out => out.map values = expected ⦄) :
    RustBinding.read r n seed tail ⦃ out => out.map
      (fun tape => (values tape.values, bytes tape.tail.deref)) =
      expected.map (·, bytes tail) ⦄ := by
  unfold RustBinding.read
  apply spec_bind first
  intro out eq
  cases out with
  | none => simp [spec_ok, ← eq]
  | some values =>
    apply spec_bind (copied tail)
    intro vec same
    simp [spec_ok, same, ← eq]

/-- The extracted controller retains the exact submitted suffix and uses it
    on both passes. The contracts describe the native calculations at the
    five callback boundaries. -/
def agrees {K T N I S C V : Type} {r : RustBinding.Replay K T N I}
    {p : Passes S C V} (corresponds : Correspondence r p) :
    Driver.BackendAgrees (native r) (backend p) where
  mapTape tape := (corresponds.values tape.values, bytes tape.tail.deref)
  read n seed tail := by
    exact read_checked r corresponds.values n seed tail _ (corresponds.walk n seed tail)
  equations statement rows hints tape := by
    unfold native RustBinding.equations backend
    dsimp only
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

/-- Facts available at an actual call to the equation solver. -/
structure Invocation {K T N I : Type} (r : RustBinding.Replay K T N I)
    (ctx : I) (tail : Slice U8) where
  raw : Slice U8
  rows : Slice U8
  hints : Slice U8
  statement : N
  count : Usize
  seed : Root
  observed : T
  admitted : Read.parts (bytes raw) (bytes rows ++ bytes hints ++ bytes tail) =
    some (bytes rows, bytes hints, bytes tail)
  rosterRoot : (bytes raw).drop 206 = Tree.digest (bytes rows)
  counted : count.val = (bytes hints).length / 80
  seeded : Driver.seed (bytes raw) (bytes rows) (bytes hints) = some (rootBytes seed)
  walked : r.walk count seed tail = ok (some observed)
  decoded : r.decode raw = ok (some statement)
  built : r.«instance» statement rows hints = ok (some ctx)

private theorem retained {K T N I : Type} (r : RustBinding.Replay K T N I)
    (count : Usize) (seed : Root) (tail : Slice U8) (tape : RustBinding.Tape T)
    (first : r.walk count seed tail ⦃ _ => True ⦄)
    (walked : RustBinding.read r count seed tail = ok (some tape)) :
    tape.tail.deref = tail ∧ r.walk count seed tail = ok (some tape.values) := by
  obtain ⟨out, evaluated, _⟩ := Driver.returns first
  unfold RustBinding.read at walked
  rw [evaluated, bind_ok] at walked
  cases out with
  | none =>
    have eq : (ok (none : Option (RustBinding.Tape T))) ⦃ out => out = some tape ⦄ := by
      change ok none = ok (some tape) at walked
      rw [walked, spec_ok]
    rw [spec_ok] at eq
    cases eq
  | some value =>
    obtain ⟨stored, done, exactTail⟩ := Driver.returns (copied tail)
    change (do let v ← alloc.slice.Slice.to_vec core.clone.CloneU8 tail
               ok (some { values := value, tail := v })) = ok (some tape) at walked
    rw [done, bind_ok] at walked
    have eq : ok (some ({ values := value, tail := stored } : RustBinding.Tape T)) ⦃
        out => out = some tape ⦄ := by rw [walked, spec_ok]
    rw [spec_ok] at eq
    have exactTape := Option.some.inj eq
    subst tape
    exact ⟨exactTail, evaluated⟩

/-- The reachable second pass starts from admitted bytes and the tape
    returned for those bytes. The build contract is scoped to decoded input. -/
structure ReachedCorrespondence {K T N I S C V : Type} (r : RustBinding.Replay K T N I)
    (p : Passes S C V) where
  values : T → V
  statement : N → S
  context : I → C
  walk (n : Usize) (seed : Root) (tail : Slice U8) :
    r.walk n seed tail ⦃ out => out.map values = p.walk n.val (rootBytes seed) (bytes tail) ⦄
  decode (raw : Slice U8) :
    r.decode raw ⦃ out => out.map statement = p.decode (bytes raw) ⦄
  build (raw rows hints tail : Slice U8) (s : N)
      (admitted : Read.parts (bytes raw) (bytes rows ++ bytes hints ++ bytes tail) =
        some (bytes rows, bytes hints, bytes tail))
      (decoded : r.decode raw = ok (some s)) :
    r.«instance» s rows hints ⦃ out => out.map context = p.build (statement s) (bytes rows) (bytes hints) ⦄
  solve (ctx : I) (tail : Slice U8) (reached : Invocation r ctx tail) :
    r.solve ctx tail ⦃ out => out.map values = p.solve (context ctx) (bytes tail) ⦄
  compare (a b : T) : r.corecmpPartialEqInst.eq a b ⦃ out => out = p.equal (values a) (values b) ⦄

def reached {K T N I S C V : Type} {r : RustBinding.Replay K T N I}
    {p : Passes S C V} (corr : ReachedCorrespondence r p) :
    Driver.ReachedBackend (native r) (backend p) where
  mapTape tape := (corr.values tape.values, bytes tape.tail.deref)
  read _ _ _ tail n seed _ _ _ _ := by
    exact read_checked r corr.values n seed tail _ (corr.walk n seed tail)
  equations statement rows hints tail n seed tape admitted root count seeded walked := by
    unfold native RustBinding.equations backend
    dsimp only
    obtain ⟨stored, first⟩ := retained r n seed tail tape
      (spec_mono (corr.walk n seed tail) (fun _ _ => trivial)) walked
    obtain ⟨s, evaluated, decoded⟩ := Driver.returns (corr.decode statement)
    rw [evaluated, bind_ok]
    cases s with
    | none => simp [spec_ok, ← decoded]
    | some s =>
      obtain ⟨ctx, built, matchesCtx⟩ := Driver.returns
        (corr.build statement rows hints tail s admitted evaluated)
      dsimp only
      rw [built, bind_ok]
      cases ctx with
      | none => simp [spec_ok, ← decoded, ← matchesCtx]
      | some ctx =>
        rw [stored]
        apply spec_bind (corr.solve ctx tail
          ⟨statement, rows, hints, s, n, seed, tape.values, admitted, root, count,
            seeded, first, evaluated, built⟩)
        intro v solved
        cases v with
        | none => simp [spec_ok, ← decoded, ← matchesCtx, ← solved]
        | some v =>
          simpa [← decoded, ← matchesCtx, ← solved] using corr.compare v tape.values

theorem verify_for_reached {K T N I S C V : Type} {r : RustBinding.Replay K T N I}
    {p : Passes S C V} (corr : ReachedCorrespondence r p) (version profile : Usize)
    (params expected : Slice U8) (pin : Bool) (statement packet : Slice U8) :
    RustRoster.verify_for (native r) version profile params expected pin statement packet ⦃ out =>
      out = Driver.verifyFor (backend p) version.val profile.val (bytes params) (bytes expected)
        pin (bytes statement) (bytes packet) ⦄ :=
  Driver.verify_for_reached (reached corr) version profile params expected pin statement packet

end NamedRoster.Tape
