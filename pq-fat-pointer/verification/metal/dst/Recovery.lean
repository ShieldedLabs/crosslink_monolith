/-!
Checked Metal host policy. Each stage represents a batch of independent commands.
The abstract device may leave arbitrary bytes after a failure. Completion status
and successful kernel results are trusted here. No Metal or Rust semantics are
assumed to have been mechanically connected to this model.
-/
namespace MetalRecovery

structure Batch (α : Type) where
  allocated : Bool
  completed : List Bool
  output : α

/-- Accumulate failures without dropping any later completion from the scan. -/
def drain (failed : Bool) : List Bool → Bool
  | [] => failed
  | ok :: rest => drain (failed || !ok) rest

theorem drain_ok (failed : Bool) (xs : List Bool) :
    drain failed xs = false ↔ failed = false ∧ ∀ x ∈ xs, x = true := by
  induction xs generalizing failed with
  | nil => simp [drain]
  | cons x xs ih => cases x <;> cases failed <;> simp [drain, ih]

variable {α : Type}

def Batch.valid (b : Batch α) : Prop :=
  b.allocated = true ∧ ∀ x ∈ b.completed, x = true

/-- Dependent stages only see a value after a complete successful batch. -/
def checked (b : Batch α) : Option α :=
  if drain (!b.allocated) b.completed then none else some b.output

theorem accepted (b : Batch α) (y : α) :
    checked b = some y ↔ b.valid ∧ b.output = y := by
  unfold checked
  cases h : drain (!b.allocated) b.completed with
  | false =>
    have ok := (drain_ok _ _).mp h
    have alloc : b.allocated = true := by simpa using ok.1
    have valid : b.valid := ⟨alloc, ok.2⟩
    simp [valid]
  | true =>
    have bad : ¬ b.valid := by
      intro ok
      have := (drain_ok (!b.allocated) b.completed).mpr ⟨by simp [ok.1], ok.2⟩
      simp [h] at this
    simp [bad]

/-- A stage gets only the preceding checked result. -/
def execute : List (α → Batch α) → α → Option α
  | [], x => some x
  | f :: fs, x => (checked (f x)).bind (execute fs)

def agrees (gpu : α → Batch α) (cpu : α → α) : Prop :=
  ∀ x, (gpu x).valid → (gpu x).output = cpu x

inductive Match : List (α → Batch α) → List (α → α) → Prop where
  | nil : Match [] []
  | cons {g f gs fs} : agrees g f → Match gs fs → Match (g :: gs) (f :: fs)

theorem stages (gs : List (α → Batch α)) (fs : List (α → α))
    (rel : Match gs fs) (x y : α) (h : execute gs x = some y) :
    y = fs.foldl (fun a f => f a) x := by
  induction rel generalizing x with
  | nil => simpa [execute, eq_comm] using h
  | @cons g f gs fs hg _ ih =>
    cases e : checked (g x) with
    | none => simp [execute, e] at h
    | some z =>
      obtain ⟨ok, hz⟩ := (accepted _ _).mp e
      have eq : z = f x := hz.symm.trans (hg x ok)
      apply ih (f x)
      simpa [execute, e, eq] using h

/-- The CPU retry starts from the restored message, regardless of failed output. -/
theorem retry (gs : List (α → Batch α)) (fs : List (α → α))
    (rel : Match gs fs) (original : α) (restore : α → α)
    (refill : ∀ damaged, restore damaged = original) (damaged : α) :
    (execute gs original).getD (fs.foldl (fun a f => f a) (restore damaged)) =
      fs.foldl (fun a f => f a) original := by
  cases e : execute gs original with
  | none => simp [refill]
  | some y => exact stages gs fs rel original y e

end MetalRecovery
