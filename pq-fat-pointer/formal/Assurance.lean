module

public import Security
public import Binding

@[expose] public section

/-! A top-level implication for the concrete two-stage encoding.
A witness here is logical existence. An efficient extraction algorithm
and bounds on these failure events remain external obligations. -/
namespace FatPointer.Assurance
open Recursive Encoding Binding Security

variable {n mu : ℕ} {S R F W P : Type} [Add F] [Mul F]
variable (encode : F → Word) (keccak : List Byte → Digest)
variable (m : Model n S R (Header × F) (Fin mu → F) F W P Digest)
variable (v : Rules S R)

def BrokenChild (s : S) (r : R) : Prop :=
  let a := v.roster s r
  (∃ w, Standalone m s r w) ∧
    (¬ v.auth s a ∨ FlatRoster.check a = false ∨
      ∃ j ∈ FlatRoster.signers a, ¬ v.signedBy s (a.key j))

/-- Every accepted invalid aggregate exposes one of three obligations.
The collision event uses bytes from the two executions in question.
The last event identifies the child and the offending property. -/
theorem invalid_vote (inj : Function.Injective encode)
    {s : Fin n → S} {rs : Fin n → R} {xs : Fin n → Fin mu → F} {p : P}
    (accepted : Accepts (model encode keccak m) s rs xs p)
    (bad : ¬ ∀ i, GoodVote v (s i) (rs i)) :
    ∃ a : Fin n → Entry mu F,
      (∀ i, Rebuild m (s i) (rs i) (a i) ∧ (a i).point = xs i) ∧
      (VMError (model encode keccak m) (digest (model encode keccak m) a) p ∨
        (∃ b : Fin n → Entry mu F, (∃ ws : Fin n → W, ∀ i, Guest m (b i) (ws i)) ∧
          (Collision keccak (ordered (inputs encode keccak native a))
            (orderedGuest (inputs encode keccak guest b)) ∨
           ∃ i, Collision keccak (native (wire encode (a i))) (guest (wire encode (b i))))) ∨
        ∃ i, BrokenChild m v (s i) (rs i)) := by
  classical
  let M := model encode keccak m
  obtain ⟨_,_,a,host,hp⟩ := accepted
  refine ⟨a,host,?_⟩
  by_cases vm : VMError M (digest M a) p
  · exact .inl vm
  by_cases binding : BindingError M a
  · obtain ⟨b,ws,_,run,mis⟩ := binding
    exact .inr (.inl ⟨b,⟨ws,run⟩,mismatch_collision encode keccak m inj mis⟩)
  obtain ⟨ws,proved⟩ := recover M (s := s) (rs := rs) (fun i => (host i).1) hp vm binding
  obtain ⟨i,hi⟩ := not_forall.mp bad
  refine .inr (.inr ⟨i,⟨ws i, proved i⟩,?_⟩)
  by_contra! ok
  exact hi ⟨ok.1,(FlatRoster.check_iff _).mp (by simpa using ok.2.1),ok.2.2⟩

end FatPointer.Assurance
