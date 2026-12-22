module
public import Stack.Reference
@[expose] public section
namespace RustStackIntro
open Aeneas Aeneas.Std Aeneas.Std.WP Result
open FlatProtocol
open RustReduction (value successive)

theorem checked_exhausted (rs : List ops.F192) (ms : List Message) (claim : Scalar) :
    (checked rs ms claim).1.isSome = true → (checked rs ms claim).2 = [] := by
  induction ms generalizing rs claim with
  | nil => cases rs <;> simp [checked]
  | cons m ms ih =>
    cases rs with
    | nil => simp [checked]
    | cons r rs =>
      by_cases valid : claim = m.check r
      · simp only [checked, ite_eq_left valid, Option.isSome_map]
        cases h : checked rs ms m.eval with
        | mk value rest =>
          have step := ih rs m.eval
          rw [h] at step
          exact step
      · simp [checked, valid]

theorem agreement (rho : ops.F192) (select : List ops.F192)
    (messages : List Message) (n : Usize) (nativeTail : ops.Transcript) (referenceTail : List FlatProtocol.Event)
    (draws : select.length = n.val) (rounds : messages.length = n.val) :
    spec (read_sumcheck (.challenge rho :: challenges select ++ messages.flatMap Message.events ++ nativeTail) n)
      fun (result, tail) =>
        let ref := (specification (select.map value) 0 []).run (messages.flatMap refEvent ++ referenceTail)
        match result with
        | .Err _ => ref = none
        | .Ok reduction =>
          ref = some ((value reduction.claim, (reduction.point.val.map value).reverse), referenceTail) ∧
            tail = nativeTail ∧ reduction.selector.val = select ∧
            reduction.weights.val.map value = successive (value rho) 11008 1 := by
  apply spec_mono (read_checked rho select messages n nativeTail draws rounds)
  rintro ⟨result,tail⟩ ⟨init,hi,hselector,hweights,agree,after⟩
  simp only [ref_rounds messages select 0 [] referenceTail (draws.trans rounds.symm), List.append_nil]
  cases eq : (checked select messages 0).1 with
  | none =>
    simp only [eq, Option.map_none] at agree ⊢
    cases result with
    | Err error => exact True.intro
    | Ok r => exact False.elim agree
  | some solution =>
    rcases solution with ⟨point, claim⟩
    simp only [eq, Option.map_some] at agree ⊢
    have consume : (checked select messages 0).2 = [] := by
      apply checked_exhausted
      simp [eq]
    cases result with
    | Err error => cases error <;> exact False.elim agree
    | Ok r =>
      rcases agree with ⟨hp,hs,hw,hc⟩
      simp only [hi, List.nil_append] at hp
      simp [hp, hc, hs, hw, hselector, hweights, after, consume]

end RustStackIntro
