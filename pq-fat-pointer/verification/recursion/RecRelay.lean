module

public import RecPacked

/-!
# Completing all the child files from *one supplied* opening assignment

The input is a parsed list of parts, its flattened public work list and
the matching private opening assignment in order. The function never
searches for a witness or uses signatures. It cannot obtain the assignment
from a public parent. The extraction experiment has to supply that step.
-/

@[expose] public section
namespace RecursiveV3.Relay
open FlatSpec Schedule

variable {K : Type}

/-- One job per nonfinal projection and one final job. -/
def width (p : Part) := p.scalars.length / 24 + 1

abbrev File := Part × Bytes

/-- Reject both missing and excess jobs or witnesses. This is a serializer,
not an admission check for arbitrary scalar bytes or hash openings. -/
def rebuild : List Part → List (Obligation K) → List Circuit.Witness → Option (List File)
  | [], js, ws => if js.isEmpty && ws.isEmpty then some [] else none
  | p :: ps, js, ws =>
    let n := width p
    if n ≤ js.length ∧ n ≤ ws.length then
      let file := p.reduction ++ Suffix.encode (js.take n) (ws.take n)
      (rebuild ps (js.drop n) (ws.drop n)).map ((p, file) :: ·)
    else none

theorem consumes (ps : List Part) (js : List (Obligation K)) (ws : List Circuit.Witness) :
    (rebuild ps js ws).isSome = true ↔
      js.length = (ps.map width).sum ∧ ws.length = (ps.map width).sum := by
  induction ps generalizing js ws with
  | nil => cases js <;> cases ws <;> simp [rebuild]
  | cons p ps ih =>
    simp only [rebuild, List.map_cons, List.sum_cons]
    split
    · rw [Option.isSome_map, ih, List.length_drop, List.length_drop]
      omega
    · simp only [Option.isSome_none, Bool.false_eq_true, false_iff]
      omega

variable [Field K] (m : Model K) (rate : Nat)

/-- The actual bytes belong to these very openings and scalar slots. -/
def Rebuilt (s : Statement) (f : File) : Prop :=
  ∃ vs jobs ws, f.1.scalars = cells m.scalar vs ∧
    defer (m.replay rate s f.1.reduction) vs = some jobs ∧
    List.Forall₂ (Enforce m.basis) jobs ws ∧
    standalone m.basis (m.replay rate s f.1.reduction) ws ∧
    f.2 = f.1.reduction ++ Suffix.encode jobs ws ∧
    Tokens.read (Suffix.widths jobs) f.2 = some (Suffix.chunks jobs ws, f.1.reduction)

/-- Retain the actual assignment across the split. Repeated children
occupy separate positions even if all the public bytes happen to agree. -/
theorem ordered {ss : List Statement} {ps : List Part} {jobs : List (Obligation K)}
    {ws : List Circuit.Witness} (red : Reduce m rate ss ps jobs)
    (ok : List.Forall₂ (Enforce m.basis) jobs ws) :
    ∃ fs, rebuild ps jobs ws = some fs ∧ fs.map Prod.fst = ps ∧
      List.Forall₂ (Rebuilt m rate) ss fs := by
  induction red generalizing ws with
  | nil =>
    cases ok
    exact ⟨[], rfl, rfl, .nil⟩
  | @cons s ss p ps vs js rest slots run _ ih =>
    have n : width p = js.length := by
      rw [width, slots, cell_count, job_count run]
      omega
    have head := List.forall₂_take js.length ok
    have tail := List.forall₂_drop js.length ok
    rw [List.take_left] at head
    rw [List.drop_left] at tail
    obtain ⟨fs, built, parts, more⟩ := ih tail
    have enough : js.length ≤ ws.length := by
      have len := ok.length_eq
      rw [List.length_append] at len
      omega
    have checked := (discharge_iff m.basis _ vs (ws.take js.length)).mp
      (show Discharged m.basis (m.replay rate s p.reduction) vs (ws.take js.length)
       from ⟨js, run, head⟩)
    refine ⟨(p, p.reduction ++ Suffix.encode js (ws.take js.length)) :: fs, ?_,
      by simp [parts], .cons ⟨vs, js, _, slots, run, head, checked.1, rfl,
        (Suffix.rebuild head p.reduction).1⟩ more⟩
    simp [rebuild, n, enough, built]

/-- A separate obligation on the native verifier is essential even
after the ordered serializer has succeeded. -/
theorem accepted {ss : List Statement} {dim : Nat} {s : Statement} {f : File}
    (flat : Nat → Statement → Bytes → Prop)
    (profile : plan rate ss = some dim) (hs : s ∈ ss)
    (read : Packed.Reads m rate ss) (dims : Follows m rate dim ss)
    (bridge : Packed.NativeBridge m rate flat ss) (built : Rebuilt m rate s f) :
    f.2.length ≤ 665496 ∧ flat rate s f.2 := by
  obtain ⟨vs, jobs, ws, _, run, ok, direct, bytes, parsed⟩ := built
  obtain ⟨_, allowed, screen⟩ := (plan_iff ..).mp profile
  rw [bytes] at parsed ⊢
  have front := (read s hs _ vs jobs run).trans_le (Packed.child_bound (screen s hs).1)
  have back := (Suffix.rebuild ok f.1.reduction).2.trans
    (Capacity.child_bound allowed (dims s hs _ vs jobs run)).2.2
  have short : (f.1.reduction ++ Suffix.encode jobs ws).length ≤ 665496 := by
    rw [List.length_append]
    omega
  exact ⟨short, bridge s hs _ vs jobs ws run ok direct parsed
    (short.trans (by decide : 665496 ≤ cap))⟩

/-- Each output belongs to the corresponding parsed part, has been
individually accepted, and obeys the length bound. -/
def Matched (flat : Nat → Statement → Bytes → Prop) (ss : List Statement)
    (wire : Bytes) (fs : List File) : Prop :=
  ∃ e, parse rate ss wire = some e ∧ fs.map Prod.fst = e.parts ∧
    List.Forall₂ (fun s f => Rebuilt m rate s f ∧ f.2.length ≤ 665496 ∧ flat rate s f.2) ss fs

theorem from_openings {ss : List Statement} {e : Envelope} {wire : Bytes} {dim : Nat}
    {jobs : List (Obligation K)} {ws : List Circuit.Witness}
    (flat : Nat → Statement → Bytes → Prop)
    (profile : plan rate ss = some dim) (read : Packed.Reads m rate ss)
    (dims : Follows m rate dim ss) (bridge : Packed.NativeBridge m rate flat ss)
    (frame : parse rate ss wire = some e) (red : Reduce m rate ss e.parts jobs)
    (ok : List.Forall₂ (Enforce m.basis) jobs ws) :
    ∃ fs, rebuild e.parts jobs ws = some fs ∧ Matched m rate flat ss wire fs := by
  obtain ⟨fs, done, parts, files⟩ := ordered m rate red ok
  refine ⟨fs, done, e, frame, parts, List.forall₂_of_length_eq_of_get files.length_eq ?_⟩
  intro i lo hi
  exact ⟨files.get lo hi, accepted m rate flat profile (List.get_mem ss ⟨i, lo⟩)
    read dims bridge (files.get lo hi)⟩

end RecursiveV3.Relay
