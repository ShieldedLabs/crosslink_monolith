module
public import NamedRosterRead
public import NamedFrame
public import CompactCaller
public import CompactRoot
public import StandardTree

@[expose] public section
namespace NamedRoster.Driver
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open Compact.Portable.Standard

structure Backend (Event : Type) where
  read : Nat → Bytes → Bytes → Option Event
  equations : Bytes → Bytes → Bytes → Event → Bool

def seed (statement rows hints : Bytes) : Option Bytes :=
  let input := statement ++ (rows ++ hints)
  if input.length ≤ 1048576 then some (FlatProtocol.Hash.hash "flat/input" input) else none

def finish {E : Type} (backend : Backend E) (statement rows hints body : Bytes) : Bool :=
  if statement.drop 206 ≠ Tree.digest rows then false else
    match seed statement rows hints with
    | none => false
    | some seedBytes =>
      match backend.read (hints.length / 80) seedBytes body with
      | none => false
      | some events => backend.equations statement rows hints events

def verify {E : Type} (backend : Backend E) (version profile : Nat)
    (params statement packet : Bytes) : Bool :=
  if Frame.lengths statement.length packet.length && Frame.supported version profile params then
    match Frame.unframe packet >>= Read.parts statement with
    | none => false
    | some (rows, hints, tail) => finish backend statement rows hints tail
  else false

def verifyFor {E : Type} (backend : Backend E) (version profile : Nat)
    (params expected : Bytes) (pin : Bool) (statement packet : Bytes) : Bool :=
  let pinned := decide (expected.length = 238 ∧ statement.length = 238) &&
    (if pin then decide (expected = statement) else
      decide (expected.take 78 = statement.take 78 ∧ expected.drop 206 = statement.drop 206))
  if pinned then verify backend version profile params statement packet else false

/-- The remaining backend must match the ordered transcript and equation
    operations. The roster and all input bytes are checked before this boundary. -/
structure BackendAgrees {K T E : Type} (native : RustRoster.Kernel K T) (lean : Backend E) where
  mapTape : T → E
  read (n : Usize) (key : Root) (tail : Slice U8) :
    native.read n key tail ⦃ out => out.map mapTape = lean.read n.val (rootBytes key) (bytes tail) ⦄
  equations (st rows hints : Slice U8) (tape : T) :
    native.equations st rows hints tape ⦃ out =>
      out = lean.equations (bytes st) (bytes rows) (bytes hints) (mapTape tape) ⦄

/-- Callbacks only need to agree when reached by the portable verifier.
    The second pass also receives evidence that the first pass returned its tape. -/
structure ReachedBackend {K T E : Type} (native : RustRoster.Kernel K T) (lean : Backend E) where
  mapTape : T → E
  read (st rows hints tail : Slice U8) (n : Usize) (key : Root)
      (admitted : Read.parts (bytes st) (bytes rows ++ bytes hints ++ bytes tail) =
        some (bytes rows, bytes hints, bytes tail))
      (root : (bytes st).drop 206 = Tree.digest (bytes rows))
      (count : n.val = (bytes hints).length / 80)
      (seeded : seed (bytes st) (bytes rows) (bytes hints) = some (rootBytes key)) :
    native.read n key tail ⦃ out => out.map mapTape = lean.read n.val (rootBytes key) (bytes tail) ⦄
  equations (st rows hints tail : Slice U8) (n : Usize) (key : Root) (tape : T)
      (admitted : Read.parts (bytes st) (bytes rows ++ bytes hints ++ bytes tail) =
        some (bytes rows, bytes hints, bytes tail))
      (root : (bytes st).drop 206 = Tree.digest (bytes rows))
      (count : n.val = (bytes hints).length / 80)
      (seeded : seed (bytes st) (bytes rows) (bytes hints) = some (rootBytes key))
      (walked : native.read n key tail = ok (some tape)) :
    native.equations st rows hints tape ⦃ out =>
      out = lean.equations (bytes st) (bytes rows) (bytes hints) (mapTape tape) ⦄

def BackendAgrees.reached {K T E : Type} {native : RustRoster.Kernel K T} {lean : Backend E}
    (laws : BackendAgrees native lean) : ReachedBackend native lean where
  mapTape := laws.mapTape
  read _ _ _ tail n key _ _ _ _ := laws.read n key tail
  equations st rows hints _ _ _ tape _ _ _ _ _ := laws.equations st rows hints tape

theorem seed_checked (statement rows hints : Slice U8) :
    RustRoster.statement_hash statement rows hints ⦃ out =>
      out.map rootBytes = seed (bytes statement) (bytes rows) (bytes hints) ⦄ := by
  unfold seed
  have order : contents (statement, rows, hints) = bytes statement ++ (bytes rows ++ bytes hints) := rfl
  rw [← order]
  dsimp only
  split
  · rename_i fits
    apply spec_mono (statement_hash statement rows hints fits)
    rintro out ⟨key, rfl, eq⟩
    simp [eq]
  · rename_i big
    apply spec_mono (statement_hash_overflow statement rows hints (by omega))
    rintro out rfl
    rfl

private def nativeFinish {K T : Type} (k : RustRoster.Kernel K T)
    (st rows hints tail : Slice U8) : Result Bool := do
  let root ← RustRoster.standard_root rows
  let same ← RustRoster.matches_root st root
  if same then
    let ready ← RustRoster.statement_hash st rows hints
    match ready with
    | none => ok false
    | some key =>
      let count ← hints.len / 80#usize
      let received ← k.read count key tail
      match received with
      | none => ok false
      | some events => k.equations st rows hints events
  else ok false

theorem returns {A : Type} {x : Result A} {P : A → Prop}
    (h : x ⦃ P ⦄) : ∃ a, x = ok a ∧ P a := by
  cases x using Result.cases with
  | ret a => exact ⟨a, rfl, (spec_ok _).mp h⟩
  | vis => simp at h
  | div => simp at h

private theorem finish_checked {K T E : Type} {k : RustRoster.Kernel K T} {backend : Backend E}
    (laws : ReachedBackend k backend) (st rows hints tail : Slice U8) (size : st.val.length = 238)
    (admitted : Read.parts (bytes st) (bytes rows ++ bytes hints ++ bytes tail) =
      some (bytes rows, bytes hints, bytes tail)) :
    nativeFinish k st rows hints tail ⦃ out =>
      out = finish backend (bytes st) (bytes rows) (bytes hints) (bytes tail) ⦄ := by
  unfold nativeFinish finish
  apply spec_bind (Tree.standard_root rows)
  intro root digest
  apply spec_bind (Compact.Portable.compare_root st root size)
  intro same checked
  rw [digest] at checked
  cases same
  · have different := fun h => Bool.false_ne_true (checked.mpr h)
    rw [ite_eq_left different]
    simp [spec_ok]
  · have sameRoot := checked.mp rfl
    simp only [sameRoot, ne_eq, not_true_eq_false, ↓reduceIte]
    apply spec_bind (seed_checked st rows hints)
    intro key hs
    rw [← hs]
    cases key with
    | none => simp [spec_ok]
    | some key =>
      step as ⟨n, count⟩
      have signerCount : n.val = (bytes hints).length / 80 := by rw [bytes_length]; scalar_tac
      have seeded := hs.symm
      simp only [Option.map_some] at seeded
      have readSpec := laws.read st rows hints tail n key admitted sameRoot signerCount seeded
      obtain ⟨out, walked, reads⟩ := returns readSpec
      rw [walked, bind_ok]

      simp only [Option.map_some]
      rw [← signerCount, ← reads]
      cases out with
      | none => simp [spec_ok]
      | some events =>
        exact laws.equations st rows hints tail n key events admitted sameRoot signerCount seeded walked

private theorem after_frame {K T E : Type} {k : RustRoster.Kernel K T} {backend : Backend E}
    (laws : ReachedBackend k backend) (st packet : Slice U8) (size : st.val.length = 238) :
    (do
      let decoded ← RustRoster.payload packet
      match decoded with
      | none => ok false
      | some body =>
        let parts ← RustRoster.admit st body
        match parts with
        | none => ok false
        | some fields =>
          let (rows, hints, tail) := fields
          nativeFinish k st rows hints tail) ⦃ out => out =
      match Frame.unframe (bytes packet) >>= Read.parts (bytes st) with
      | none => false
      | some (rows, hints, tail) => finish backend (bytes st) rows hints tail ⦄ := by
  apply spec_bind (Frame.unframe_checked packet)
  intro body decoded
  rw [← decoded]
  cases body with
  | none => simp [spec_ok]
  | some body =>
    simp only [Option.map_some]
    rw [show (some (bytes body) >>= Read.parts (bytes st)) = Read.parts (bytes st) (bytes body) from rfl]
    apply spec_bind (Read.agrees st body)
    intro parts partitioned
    rw [← partitioned]
    rcases parts with _ | ⟨rows, hints, tail⟩
    · simp [readParts, spec_ok]
    · have accepted : Read.parts (bytes st) (bytes body) = some (bytes rows, bytes hints, bytes tail) :=
        partitioned.symm
      have assembled := (Read.parts_layout accepted).2.2.2
      rw [assembled] at accepted
      exact finish_checked laws st rows hints tail size accepted

theorem verify_reached {K T E : Type} {k : RustRoster.Kernel K T} {backend : Backend E}
    (laws : ReachedBackend k backend) (version profile : Usize) (params st packet : Slice U8) :
    RustRoster.verify k version profile params st packet ⦃ out =>
      out = verify backend version.val profile.val (bytes params) (bytes st) (bytes packet) ⦄ := by
  unfold RustRoster.verify verify
  dsimp only
  rw [Frame.dimensions]
  simp only [bind_ok, Slice.len_val, Slice.length, bytes_length]
  split
  · rename_i fits
    apply spec_bind (Frame.supported_checked version profile params)
    rintro _ rfl
    split
    · rename_i enabled
      have size : st.val.length = 238 := (of_decide_eq_true fits).1
      rw [ite_eq_left (by simp [fits, enabled])]
      exact after_frame laws st packet size
    · simp_all [spec_ok]
  · simp_all [spec_ok]

private theorem pin_iff (expected statement : Bytes) (pin : Bool) :
    (decide (expected.length = 238 ∧ statement.length = 238) &&
      (if pin then decide (expected = statement) else
        decide (expected.take 78 = statement.take 78 ∧ expected.drop 206 = statement.drop 206))) = true ↔
    Compact.Portable.CallerCheck.Pinned expected pin statement := by
  cases pin <;> simp [Compact.Portable.CallerCheck.Pinned]

theorem verify_for_reached {K T E : Type} {k : RustRoster.Kernel K T} {backend : Backend E}
    (laws : ReachedBackend k backend) (version profile : Usize) (params expected : Slice U8)
    (pin : Bool) (st packet : Slice U8) :
    RustRoster.verify_for k version profile params expected pin st packet ⦃ out =>
      out = verifyFor backend version.val profile.val (bytes params) (bytes expected) pin
        (bytes st) (bytes packet) ⦄ := by
  unfold RustRoster.verify_for verifyFor
  dsimp only
  rw [Frame.dimensions]
  simp only [bind_ok, Slice.len_val, Slice.length]
  split
  · apply spec_bind (Compact.Portable.CallerCheck.compare expected st pin)
    intro ok pinned
    have checked := pinned.trans (pin_iff (bytes expected) (bytes st) pin).symm
    cases ok
    · have no := fun h => Bool.false_ne_true (checked.mpr h)
      rw [ite_eq_right no]
      simp [spec_ok]
    · have yes := checked.mp rfl
      rw [ite_eq_left yes]
      exact verify_reached laws version profile params st packet
  · rename_i bad
    have no : Frame.lengths (bytes st).length (bytes packet).length = false := by
      simpa using Bool.eq_false_of_not_eq_true bad
    have failVerify : verify backend version.val profile.val (bytes params) (bytes st) (bytes packet) = false := by
      unfold verify
      rw [no]
      rfl
    simp only [failVerify, ite_self, spec_ok]

theorem verify_checked {K T E : Type} {k : RustRoster.Kernel K T} {backend : Backend E}
    (laws : BackendAgrees k backend) (version profile : Usize) (params st packet : Slice U8) :
    RustRoster.verify k version profile params st packet ⦃ out =>
      out = verify backend version.val profile.val (bytes params) (bytes st) (bytes packet) ⦄ :=
  verify_reached laws.reached version profile params st packet

theorem verify_for_checked {K T E : Type} {k : RustRoster.Kernel K T} {backend : Backend E}
    (laws : BackendAgrees k backend) (version profile : Usize) (params expected : Slice U8)
    (pin : Bool) (st packet : Slice U8) :
    RustRoster.verify_for k version profile params expected pin st packet ⦃ out =>
      out = verifyFor backend version.val profile.val (bytes params) (bytes expected) pin
        (bytes st) (bytes packet) ⦄ :=
  verify_for_reached laws.reached version profile params expected pin st packet

end NamedRoster.Driver
