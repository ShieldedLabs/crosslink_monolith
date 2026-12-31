module
public import NamedSolver
public import Legacy.NativeCaller

@[expose] public section
namespace NamedRoster.FirstPass
open Aeneas Aeneas.Std Result WP RustPilot
open HistoricalCompact.Portable

abbrev NativeRead := RustNonce.transcript.Read
structure Opening where
  index : Nat
  leaf : List Nat
  siblings : List Bytes
  deriving DecidableEq

structure Observation where
  scalars : List Nat
  openings : List (List Opening)
  deriving DecidableEq

def opening (p : MerkleFrontier.Path) : Opening := ⟨p.leafIndex, p.leaf, p.siblings⟩

def record (r : ReadStore.Contents) : Observation :=
  ⟨r.scalars, r.openings.map (List.map opening)⟩

def view (native : NativeRead) : Observation := record (ReadStore.view native)

def expected (n : Nat) (seed tail : Bytes) : Option Observation :=
  (HistoricalCompact.Portable.readFrom n seed tail >>= ReadStore.capture tail).map record

theorem walk (n : Usize) (seed : Root) (tail : Slice U8) :
    NativeCaller.walk n seed tail ⦃ out => out.map view = expected n.val (rootBytes seed) (bytes tail) ⦄ := by
  obtain ⟨es, run, same⟩ :=
    Driver.returns (NativeSchedule.replay_exact n seed tail)
  have result := NativeCaller.walk_checked n seed tail
  rw [run, spec_ok, same] at result
  apply spec_mono result
  intro out reads
  cases out with
  | none =>
    change readFrom n.val (rootBytes seed) (bytes tail) = none at reads
    simp [expected, reads]
  | some raw =>
    obtain ⟨events, found, held⟩ := reads
    change readFrom n.val (rootBytes seed) (bytes tail) = some events at found
    change ReadStore.capture (bytes tail) events = some (ReadStore.view raw) at held
    simp [expected, view, found, held]

private theorem opening_inj : Function.Injective opening := by
  rintro ⟨i,w,s⟩ ⟨j,v,t⟩ h
  simp only [opening, Opening.mk.injEq] at h
  obtain ⟨rfl,rfl,rfl⟩ := h
  rfl

private theorem record_inj : Function.Injective record := by
  rintro ⟨s,o⟩ ⟨t,p⟩ h
  simp only [record, Observation.mk.injEq] at h
  obtain ⟨rfl, eq⟩ := h
  have same := List.map_injective_iff.mpr
    (List.map_injective_iff.mpr opening_inj) eq
  subst p
  rfl

theorem compare (x y : NativeRead) :
    RustNonce.transcript.Read.Insts.CoreCmpPartialEqRead.eq x y
      ⦃ out => out = decide (view x = view y) ⦄ := by
  apply spec_mono (ReadStore.comparison x y)
  intro b checked
  apply Bool.eq_iff_iff.mpr
  rw [checked, decide_eq_true_eq]
  exact ⟨congrArg record, fun same => record_inj same⟩

def native (solve : RustInstance.Instance → Slice U8 → Result (Option NativeRead)) :
    Solver.Operations NativeRead where
  walk := NativeCaller.walk
  solve := solve
  compare := RustNonce.transcript.Read.Insts.CoreCmpPartialEqRead

def reference (solve : Solver.Input → Bytes → Option Observation) :
    Solver.Specification Observation where
  walk := expected
  solve := solve
  equal x y := decide (x = y)

theorem verify_for
    (solve : RustInstance.Instance → Slice U8 → Result (Option NativeRead))
    (equations : Solver.Input → Bytes → Option Observation)
    (solve_checked : ∀ ctx tail,
      solve ctx tail ⦃ out => out.map view = equations (Solver.input ctx) (bytes tail) ⦄)
    (version profile : Usize) (params expected : Slice U8) (pin : Bool) (st packet : Slice U8) :
    RustRoster.verify_for (Tape.native (Solver.native (native solve))) version profile params
      expected pin st packet ⦃ out => out = Driver.verifyFor (Tape.backend (Solver.reference (reference equations)))
        version.val profile.val (bytes params) (bytes expected) pin (bytes st) (bytes packet) ⦄ := by
  apply Solver.verify_for (body := { values := view, walk := walk, solve := solve_checked, compare := compare })

end NamedRoster.FirstPass
