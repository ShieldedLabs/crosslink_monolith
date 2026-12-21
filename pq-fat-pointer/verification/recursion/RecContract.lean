module

public import RecWalk
public import RecReference
public import FlatApplication

/-!
# One parent over an ordered list of complete flat votes

The mathematical circuit checks a forest. The public transcript, the
compressed argument for that forest and flat soundness are explicit
interfaces. They are not supplied by the deterministic split.
-/

@[expose] public section
namespace RecursiveV3
open FlatSpec

variable {K : Type} [Field K]

/-- The same representation is used at every slot in one configuration. -/
def cells (enc : K ≃ Octets 24) (xs : List K) : Bytes :=
  xs.flatMap fun x => (enc x).val

omit [Field K] in
theorem cell_count (enc : K ≃ Octets 24) (vs : List K) :
    (cells enc vs).length = 24 * vs.length := by
  induction vs with
  | nil => rfl
  | cons a vs ih =>
    change ((enc a).val ++ cells enc vs).length = _
    rw [List.length_append, (enc a).property, ih, List.length_cons, Nat.mul_succ, Nat.add_comm]

omit [Field K] in
theorem cells_unique (enc : K ≃ Octets 24) : Function.Injective (cells enc) := by
  intro a b h
  have len : a.length = b.length := by
    have e := congrArg List.length h
    rw [cell_count, cell_count] at e
    omega
  induction a generalizing b with
  | nil => cases b <;> simp_all
  | cons x xs ih =>
    cases b with
    | nil => simp at len
    | cons y ys =>
      change (enc x).val ++ cells enc xs = (enc y).val ++ cells enc ys at h
      obtain ⟨e, rest⟩ := List.append_inj h ((enc x).property.trans (enc y).property.symm)
      exact congrArg₂ List.cons (enc.injective (Subtype.ext e)) (ih rest (Nat.succ.inj len))

/-- Includes the profile and the precise preimage of the keyed merge hash.
The seed does not include the parent proof body. -/
structure Input (K : Type) where
  rate : Nat
  preimage : Bytes
  jobs : List (Obligation K)

def Input.domain (i : Input K) := tag ++ [UInt8.ofNat i.rate]

structure Model (K : Type) [Field K] where
  basis : Circuit.Basis K
  scalar : K ≃ Octets 24
  /-- Public replay, including native admission and checked terminal condition. -/
  replay : Nat → Statement → Bytes → Walk K
  /-- Native verification of the packed parent proof, including full consumption. -/
  verifyBody : Input K → Bytes → Prop
  /-- Making a proof may fail. Successful outputs also have a size obligation. -/
  proveBody : Input K → List Circuit.Witness → Option Bytes

variable (m : Model K) (rate : Nat)

/-- All obligations of each child appear, in order and without truncation.
A failed native replay, bad slot count, or unmatched child has no constructor. -/
inductive Reduce : List Statement → List Part → List (Obligation K) → Prop where
  | nil : Reduce [] [] []
  | cons {s ss p ps vs jobs rest} :
      p.scalars = cells m.scalar vs →
      defer (m.replay rate s p.reduction) vs = some jobs →
      Reduce ss ps rest →
      Reduce (s :: ss) (p :: ps) (jobs ++ rest)

def Own (s : Statement) (p : Part) : Prop :=
  let walk := m.replay rate s p.reduction
  ∃ ws, standalone m.basis walk ws ∧ p.scalars = cells m.scalar (collect m.basis walk ws)

def Realized (jobs : List (Obligation K)) : Prop :=
  ∃ ws, List.Forall₂ (Enforce m.basis) jobs ws

theorem realized_append (a b : List (Obligation K)) :
    Realized m (a ++ b) ↔ Realized m a ∧ Realized m b := by
  have cons (x : Obligation K) (xs : List (Obligation K)) :
      Realized m (x :: xs) ↔ (∃ w, Enforce m.basis x w) ∧ Realized m xs := by
    constructor
    · rintro ⟨ws, h⟩
      cases h with
      | cons e tail => exact ⟨⟨_, e⟩, _, tail⟩
    · rintro ⟨⟨w, e⟩, ws, tail⟩
      exact ⟨w :: ws, .cons e tail⟩
  induction a with
  | nil =>
    have h : Realized m [] := ⟨[], .nil⟩
    simp [h]
  | cons x xs ih =>
    exact (cons x (xs ++ b)).trans ((and_congr_right (fun _ => ih)).trans
      (and_assoc.symm.trans (and_congr_left (fun _ => (cons x xs).symm))))

theorem reduce_unique {ss : List Statement} {ps : List Part} {xs ys : List (Obligation K)}
    (a : Reduce m rate ss ps xs) (b : Reduce m rate ss ps ys) : xs = ys := by
  induction a generalizing ys with
  | nil => cases b; rfl
  | cons e d _ ih =>
    cases b with
    | cons f k rest =>
      have eq := cells_unique m.scalar (e.symm.trans f)
      subst_vars
      have same := Option.some.inj (d.symm.trans k)
      exact congrArg₂ List.append same (ih rest)

theorem recover {ss : List Statement} {ps : List Part} {jobs : List (Obligation K)}
    (h : Reduce m rate ss ps jobs) (ok : Realized m jobs) :
    List.Forall₂ (Own m rate) ss ps := by
  induction h with
  | nil => exact .nil
  | @cons s ss p ps vs jobs rest e d _ ih =>
    obtain ⟨⟨ws, good⟩, more⟩ := (realized_append m jobs rest).mp ok
    obtain ⟨direct, rfl⟩ := (discharge_iff ..).mp
      (show Discharged m.basis (m.replay rate s p.reduction) vs ws from ⟨jobs, d, good⟩)
    exact .cons ⟨ws, direct, e⟩ (ih more)

/-- This is the deterministic theorem for a whole forest, at the exact
equation level. It needs neither independent samples nor hash injectivity. -/
theorem forest_iff (ss : List Statement) (ps : List Part) :
    (∃ jobs, Reduce m rate ss ps jobs ∧ Realized m jobs) ↔
    List.Forall₂ (Own m rate) ss ps := by
  constructor
  · rintro ⟨jobs, h, ok⟩
    exact recover m rate h ok
  · intro h
    induction h with
    | nil => exact ⟨[], .nil, [], .nil⟩
    | @cons s p ss ps h _ ih =>
      obtain ⟨ws, direct, exactBytes⟩ := h
      let walk := m.replay rate s p.reduction
      obtain ⟨jobs, replay, good⟩ :=
        (discharge_iff m.basis walk (collect m.basis walk ws) ws).mpr ⟨direct, rfl⟩
      obtain ⟨rest, restOk, realized⟩ := ih
      exact ⟨_, .cons exactBytes replay restOk,
        (realized_append m jobs rest).mpr ⟨⟨ws, good⟩, realized⟩⟩

end RecursiveV3
