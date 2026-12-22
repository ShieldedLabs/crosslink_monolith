module

public import CompactKernels

/-!
Composition on arbitrary machine slices. The extracted functions themselves
decide all early exits. Every successful call to the cryptographic backend
receives exactly the admitted subslices of this request.
-/

@[expose] public section
namespace Compact.Portable
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatContract FlatProtocol

set_option maxHeartbeats 1500000
variable {K T : Type} {k : RustRoster.Kernel K T} {rel : T → List Event → Prop}

def admitted (backend : RustRoster.Kernel K T) (st data : Slice U8) : Result Bool := do
  let parts ← RustRoster.admit st data
  match parts with
  | none => ok false
  | some t =>
    let (rows, hints, tail) := t
    complete backend st rows hints tail

theorem admitted_spec (laws : Laws k rel) (st data : Slice U8)
    (size : (bytes data).length + 12 ≤ cap) :
    admitted k st data ⦃ b => b = afterFrame (bytes st) (bytes data) ⦄ := by
  unfold admitted
  apply spec_bind (admit_spec st data)
  intro parts h
  obtain ⟨n, pass, eq⟩ := h
  have partsEq := eq.trans (Admission.parts_eq _ _ n pass)
  unfold afterFrame
  rw [← partsEq]
  rcases parts with _ | ⟨rows, hints, tail⟩
  · simp [readParts, spec_ok]
  · have adm : RosterReference.admit (bytes st) (bytes data) =
        some (bytes rows, bytes hints, bytes tail) := partsEq.symm
    obtain ⟨s, r, raw, roster, good, len, layout, _⟩ :=
      (parts_iff ..).mp ((RosterReference.admit_iff ..).mp adm)
    rw [layout] at size
    exact complete_spec laws ⟨st, rows, hints, tail, s, r, raw, roster, good, len, size⟩

def withPayload (backend : RustRoster.Kernel K T) (st proof : Slice U8) : Result Bool := do
  let data ← RustRoster.payload proof
  match data with
  | none => ok false
  | some d => admitted backend st d

theorem withPayload_spec (laws : Laws k rel) (st proof : Slice U8)
    (size : proof.val.length ≤ cap) :
    withPayload k st proof ⦃ b => b =
      match unframe (bytes proof) with
      | none => false
      | some d => afterFrame (bytes st) d ⦄ := by
  unfold withPayload
  apply spec_bind (payload proof)
  intro part eq
  rw [← eq]
  cases part with
  | none => simp [spec_ok]
  | some d =>
    obtain ⟨body, enc, part⟩ := (unframe_iff (bytes proof) (bytes d)).mp eq.symm
    rw [← bytes_length, enc, frame_size] at size
    exact admitted_spec laws st d (by rw [part, body.2.property, Nat.add_comm]; exact size)

/-- The complete extracted driver on arbitrary inputs. For any backend
    obeying the three declared laws, this is a total-correctness theorem. -/
theorem driver (laws : Laws k rel) (v f : Usize) (params st proof : Slice U8) :
    RustRoster.verify k v f params st proof ⦃ b =>
      b = verify (config v f params) ⟨bytes st, bytes proof⟩ ⦄ := by
  unfold RustRoster.verify verify
  dsimp only
  rw [dimensions]
  simp only [Slice.len_val, Slice.length, bytes_length, bind_ok]
  split
  · rename_i yes
    apply spec_bind (supported v f params)
    intro on eq
    subst on
    split
    · rename_i enabled
      rw [ite_eq_left (by simp [yes, enabled])]
      have ok : st.val.length = 238 ∧ proof.val.length ≤ cap ∧ 12 ≤ proof.val.length :=
        of_decide_eq_true yes
      exact withPayload_spec laws st proof ok.2.1
    · rename_i disabled
      simp [spec_ok, disabled]
  · rename_i bad
    simp [spec_ok, bad]

/-- The model has no permission to inspect bytes on this path.
    The equality follows by executing only the first length comparisons. -/
theorem lengths_reject (backend : RustRoster.Kernel K T) (v f : Usize)
    (params st proof : Slice U8)
    (bad : st.val.length ≠ 238 ∨ cap < proof.val.length ∨ proof.val.length < 12) :
    RustRoster.verify backend v f params st proof = ok false := by
  have early : lengths st.val.length proof.val.length = false := by
    unfold cap at bad
    simp only [lengths, decide_eq_false_iff_not]
    omega
  unfold RustRoster.verify
  dsimp only
  rw [dimensions]
  simp only [Slice.len_val, Slice.length, early, bind_ok, Bool.false_eq_true, ↓reduceIte]

theorem reference_kernel (v f : Usize) (params st proof : Slice U8) :
    RustRoster.verify leanKernel v f params st proof ⦃ b =>
      b = true ↔ Accepts candidate (config v f params) ⟨bytes st, bytes proof⟩ ⦄ := by
  apply spec_mono (driver lean_laws v f params st proof)
  intro b h
  rw [h, verify_iff Honest.emit]
  rfl

end Compact.Portable
