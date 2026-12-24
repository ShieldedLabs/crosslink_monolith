module
public import FirstPassBridge
public import RustEquations.Funs

@[expose] public section
namespace NamedRoster.NativeSolverEntry
open Aeneas Aeneas.Std Result WP RustPilot RustEquations
open Compact.Portable.Standard (Root rootBytes)

abbrev Tape := v5.binding.Tape typed.Read
abbrev solve (s : SecondPass) :=
  @v5.Solver.Insts.Rust_equationsV5BindingReplayReadStatementInstance.solve s
abbrev read (s : SecondPass) := @v5.Native.Insts.Rust_equationsKernelTapeRead.read s
abbrev equations (s : SecondPass) := @v5.Native.Insts.Rust_equationsKernelTapeRead.equations s

def kernel (s : SecondPass) : RustRoster.Kernel Unit Tape where
  read := read s
  equations := equations s

def tape (t : Tape) : RustBinding.Tape typed.Read := ⟨t.values, t.tail⟩

def ordinary : core.result.Result typed.Read typed.Error → Option typed.Read
  | .Ok r => some r
  | .Err _ => none

theorem solve_eq (s : SecondPass) (ctx : typed.Instance) (tail : Slice U8) :
    solve s ctx tail = (do let out ← s.run ctx tail; ok (ordinary out)) := by
  change Aeneas.Std.bind (s.run ctx tail) _ = Aeneas.Std.bind (s.run ctx tail) _
  congr 1
  funext out
  cases out <;> rfl

abbrev ops (s : SecondPass) := Solver.native (FirstPass.native (solve s))

theorem equations_eq (s : SecondPass) (st rows hints : Slice U8) (t : Tape) :
    equations s st rows hints t = RustBinding.equations (ops s) st rows hints (tape t) := rfl

theorem read_eq (s : SecondPass) (n : Usize) (seed : Root) (p : Slice U8) :
    (do let out ← read s n seed p; ok (out.map tape)) =
      RustBinding.read (ops s) n seed p := by
  simp only [read, v5.Native.Insts.Rust_equationsKernelTapeRead.read,
    v5.binding.read, RustBinding.read, Aeneas.Std.bind_assoc, ops, Solver.native, FirstPass.native]
  congr 1
  funext value
  cases value
  · rw [bind_ok]
    rfl
  · rw [Aeneas.Std.bind_assoc]
    congr 1
    funext v
    rw [bind_ok]
    rfl

theorem from_map {A B : Type} {x : Result A} (map : A → B) {P : B → Prop}
    (h : (do let a ← x; ok (map a)) ⦃ P ⦄) : x ⦃ a => P (map a) ⦄ := by
  cases x using Result.cases with
  | ret a => simpa [bind_ok, spec_ok] using h
  | vis => simp at h
  | div => simp at h

def reference (check : Solver.Input → Bytes → Option FirstPass.Observation) :=
  Tape.backend (Solver.reference (FirstPass.reference check))

/-- Only the native equation body remains in this contract. Its call follows
    successful front-end admission and a successful native transcript walk. -/
def SecondLaw (s : SecondPass) (check : Solver.Input → Bytes → Option FirstPass.Observation) : Prop :=
  ∀ ctx tail, Tape.Invocation (ops s) ctx tail →
    s.run ctx tail ⦃ out =>
      (ordinary out).map FirstPass.view = check (Solver.input ctx) (bytes tail) ⦄

def body (s : SecondPass) (check : Solver.Input → Bytes → Option FirstPass.Observation)
    (law : SecondLaw s check) :
    Solver.ReachedProofBody (FirstPass.native (solve s)) (FirstPass.reference check) where
  values := FirstPass.view
  walk := FirstPass.walk
  solve ctx tail reached := by
    change solve s ctx tail ⦃ out => out.map FirstPass.view = check (Solver.input ctx) (bytes tail) ⦄
    rw [solve_eq]
    apply spec_bind (law ctx tail reached)
    intro out checked
    exact (spec_ok _).mpr checked
  compare := FirstPass.compare

def correspondence (s : SecondPass) (check : Solver.Input → Bytes → Option FirstPass.Observation)
    (law : SecondLaw s check) : Driver.ReachedBackend (kernel s) (reference check) := by
  let portable := Tape.reached (Solver.correspondence (body s check law))
  refine {
    mapTape := fun t => portable.mapTape (tape t)
    read := ?_
    equations := ?_
  }
  · intro st rows hints tail n seed admitted root count seeded
    have checked := portable.read st rows hints tail n seed admitted root count seeded
    change RustBinding.read (ops s) n seed tail ⦃ _ ⦄ at checked
    rw [← read_eq] at checked
    simpa only [Option.map_map, Function.comp_def, kernel, reference] using from_map (Option.map tape) checked
  · intro st rows hints tail n seed t admitted root count seeded walked
    have walked' : RustBinding.read (ops s) n seed tail = ok (some (tape t)) := by
      rw [← read_eq]
      change read s n seed tail = ok (some t) at walked
      rw [walked, bind_ok]
      rfl
    have checked := portable.equations st rows hints tail n seed (tape t)
      admitted root count seeded walked'
    change RustBinding.equations (ops s) st rows hints (tape t) ⦃ _ ⦄ at checked
    rw [← equations_eq] at checked
    exact checked

end NamedRoster.NativeSolverEntry
