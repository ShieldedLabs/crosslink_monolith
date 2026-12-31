module
public import Legacy.LinkParallel.Join
@[expose] public section
namespace SignerDispatch
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup HistoricalProtocol FlatSpec
open HistoricalCompact.Portable RustLinksTape FatPointer.Wiring LinkParallel
open NativeWire (Point Ctx Reply Output Coefficients pack reply)
open scoped FlatTranspose
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 500000

variable {Job : Type}
abbrev Run (Job : Type) := Job → Result Output
def fold (f : Run Job) (xs : List Job) :=
  (xs.map fun x => LinkRun.observe (f x)).foldr Lookup.combine (some 0)

theorem cons (f : Run Job) (x : Job) (xs : List Job) :
    fold f (x::xs) = Lookup.combine (LinkRun.observe (f x)) (fold f xs) := rfl

theorem append (f : Run Job) (xs ys : List Job) :
    fold f (xs ++ ys) = Lookup.combine (fold f xs) (fold f ys) := by
  induction xs with
  | nil => exact (Lookup.neutral _).2.symm
  | cons x xs ih => rw [List.cons_append,cons,cons,ih,Lookup.assoc]

theorem perm (f : Run Job) {xs ys : List Job} (h : xs.Perm ys) :
    fold f xs = fold f ys := by
  induction h with
  | nil => rfl
  | cons a _ ih => rw [cons,cons,ih]
  | swap x y xs =>
    rw [cons,cons,cons,cons,←Lookup.assoc,←Lookup.assoc,
      Lookup.comm (LinkRun.observe (f y)) (LinkRun.observe (f x))]
  | trans _ _ a b => exact a.trans b

/-- Successful execution covers the jobs, preserving their indices.
A propagated worker rejection need only have one observed source.
Joined uses the checked Rust additions. No join is needed on failure. -/
inductive Reduced (f : Run Job) : List Job → Reply → Prop where
  | empty : Reduced f [] (reply (some 0))
  | one {x v} : f x = ok v → Reduced f [x] (reply (v.map LinkRun.recover))
  | join {xs ys a b c} : Reduced f xs (.Ok a) → Reduced f ys (.Ok b) →
      Joined a b c → Reduced f (xs ++ ys) (.Ok c)
  | cancel {xs ys err} : Reduced f xs (.Err err) → Reduced f (xs ++ ys) (.Err err)
  | reorder {xs ys a} : xs.Perm ys → Reduced f xs a → Reduced f ys a

theorem ordered (f : Run Job) {xs : List Job} {out : Reply} (h : Reduced f xs out) :
    out = reply (fold f xs) := by
  induction h with
  | empty => rfl
  | @one x v hv =>
    rw [cons,hv,show fold f [] = some 0 by rfl,(Lookup.neutral _).1];rfl
  | @join xs ys a b c _ _ hj ih ig =>
    rw [append]
    cases hx : fold f xs <;> rw [hx] at ih
    · contradiction
    cases hy : fold f ys <;> rw [hy] at ig
    · contradiction
    simp only [reply,core.result.Result.Ok.injEq] at ih ig
    subst a b
    exact congrArg core.result.Result.Ok (unique _ _ _ _ hj (joined _ _))
  | @cancel xs ys err _ ih =>
    rw [append]
    cases hx : fold f xs <;> rw [hx] at ih
    · exact ih
    · contradiction
  | reorder p _ ih => rw [←perm f p];exact ih
theorem possible (f : Run Job) (xs : List Job) (h : ∀ x ∈ xs,∃ v,f x = ok v) :
    Reduced f xs (reply (fold f xs)) := by
  induction xs with
  | nil => exact .empty
  | cons x xs ih =>
    obtain ⟨v,hv⟩ := h x (by simp)
    have one := Reduced.one hv
    have tail := ih (fun x hx => h x (by simp [hx]))
    rw [cons,hv]
    cases v with
    | none => exact Reduced.cancel (ys := xs) one
    | some z =>
      cases e : fold f xs with
      | none =>
        rw [e] at tail
        exact Reduced.reorder List.perm_append_comm (Reduced.cancel (ys := [x]) tail)
      | some a =>
        rw [e] at tail
        exact Reduced.join one tail (joined (LinkRun.recover z) a)

theorem possible_iff (f : Run Job) (xs : List Job) (h : ∀ x ∈ xs,∃ v,f x = ok v)
    (out : Reply) : Reduced f xs out ↔ out = reply (fold f xs) :=
  ⟨ordered f,fun eq => eq.symm ▸ possible f xs h⟩

end
end SignerDispatch
