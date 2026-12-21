module

public import CompactAgreement

/-!
An instruction-count model for the Rust driver's length gate. On the
negative path the translated body can be reduced without the continuation,
without any byte read, and without evaluating any cryptographic primitive.
This abstract accounting does not measure cycle counts or native stack use.
-/

@[expose] public section
namespace Compact.Portable.Gate
open FlatContract FlatProtocol
open Aeneas Aeneas.Std Aeneas.Std.Result

/-- The only operands allowed before the gate are lengths already present
    in the two borrowed slice descriptors. Each test includes its branch. -/
inductive Test where
  | statementSize
  | proofMaximum
  | proofMinimum
deriving DecidableEq

def Test.holds (s p : Nat) : Test → Bool
  | .statementSize => decide (s = 238)
  | .proofMaximum => decide (p ≤ 1048576)
  | .proofMinimum => decide (12 ≤ p)

def program := [Test.statementSize, .proofMaximum, .proofMinimum]

/-- Stop at the first negative test and charge it as well. -/
def evaluate (s p : Nat) : List Test → Bool × List Test
  | [] => (true, [])
  | t :: ts =>
    if t.holds s p then
      let out := evaluate s p ts
      (out.1, t :: out.2)
    else (false, [t])

theorem decision (s p : Nat) : (evaluate s p program).1 = lengths s p := by
  by_cases a : s = 238 <;> by_cases b : p ≤ 1048576 <;> by_cases c : 12 ≤ p <;>
    simp [program, evaluate, Test.holds, lengths, a, b, c]

theorem count (s p : Nat) (ts : List Test) : (evaluate s p ts).2.length ≤ ts.length := by
  induction ts with
  | nil => simp [evaluate]
  | cons t ts ih =>
    rw [evaluate]
    split <;> simp [ih]

/-- The trace agrees with the translated length function for any word inputs. -/
theorem extracted (s p : Usize) :
    RustRoster.dimensions s p = ok (evaluate s.val p.val program).1 := by
  rw [decision, dimensions]

def passed {K T : Type} (k : RustRoster.Kernel K T) (v f : Usize)
    (params st proof : Slice U8) : Result Bool := do
  let on ← RustRoster.supported v f params
  if on then withPayload k st proof else ok false

/-- Instrumenting the gate preserves the complete program, independently of
    how much work its continuation would do or whether it would succeed. -/
theorem instrumentation {K T : Type} (k : RustRoster.Kernel K T) (v f : Usize)
    (params st proof : Slice U8) :
    RustRoster.verify k v f params st proof =
      if (evaluate st.val.length proof.val.length program).1 then
        passed k v f params st proof
      else ok false := by
  unfold RustRoster.verify
  dsimp only
  rw [extracted]
  simp only [Slice.len_val, Slice.length, bind_ok]
  rfl

/-- Two descriptor length loads. Each writes one eight-byte temporary.
    Tests only branch on these values. The trace is a mathematical list,
    never materialized by the Rust verifier. Any cost of the successful
    continuation is supplied separately and charged on the success path. -/
def charge (ts : List Test) : Resources :=
  ⟨0, 0, 2 * 8, 2 + ts.length⟩

def total (a b : Resources) : Resources :=
  ⟨a.statementBytesRead + b.statementBytesRead, a.proofBytesRead + b.proofBytesRead,
    a.peakScratchBytes + b.peakScratchBytes, a.steps + b.steps⟩

def cost (later : Config → Request → Resources) (c : Config) (r : Request) : Resources :=
  let out := evaluate r.statement.length r.proof.length program
  let prefixCost := charge out.2
  if out.1 then total prefixCost (later c r) else prefixCost

theorem reject (later : Config → Request → Resources) :
    RejectsEarly candidate slice64 16 5 (cost later) := by
  intro c r _ _ bad
  change r.statement.length ≠ 238 ∨ 1048576 < r.proof.length at bad
  have no : (evaluate r.statement.length r.proof.length program).1 = false := by
    rw [decision, lengths, decide_eq_false_iff_not]
    omega
  have n := count r.statement.length r.proof.length program
  change _ ≤ 3 at n
  simp [cost, no, charge]
  omega

/-- Logical verification goals in this instruction model. A separate
    simulation of compiled code is needed for real resource guarantees. -/
theorem goals {K T : Type} {k : RustRoster.Kernel K T}
    {rel : T → List Event → Prop} (laws : Laws k rel)
    (later : Config → Request → Resources) :
    VerifierGoals candidate reference (run k) (cost later) 16 5 :=
  ⟨reference_refines, portable_refines laws _, reject later⟩

end Compact.Portable.Gate
