module
import all Init.Control.State
import all Init.Control.Option
import all TapeSchedule
public import WhirReplay

/-! Chronological events of successful independent reads.  The cursor
    stores them in reverse order, while the equation reader consumes
    them from the front.  No equality of distinct events is assumed. -/
@[expose] public section
namespace Compact.Portable.WhirTape
open FlatSpec FlatProtocol FlatProtocol.Algebra
set_option maxHeartbeats 1400000

def Delta (c d : Cursor) (xs : List Event) : Prop :=
  d.events.reverse = c.events.reverse ++ xs

theorem Delta.then_ {a b c : Cursor} {xs ys : List Event}
    (p : Delta a b xs) (q : Delta b c ys) : Delta a c (xs ++ ys) := by
  unfold Delta at *
  rw [q,p,List.append_assoc]

theorem Delta.one {c d : Cursor} {e : Event} (p : d.events = e :: c.events) :
    Delta c d [e] := by simp [Delta,p]

theorem steps {α β : Type} {f : Walk α} {g : α → Walk β} {c d : Cursor} {y : β}
    (h : (f >>= g).run c = some (y,d)) :
    ∃ x b, f.run c = some (x,b) ∧ (g x).run b = some (y,d) := by
  cases h₁ : f.run c with
  | none => simp [h₁] at h
  | some p => obtain ⟨x,b⟩ := p; exact ⟨x,b,rfl,by simpa [h₁] using h⟩

def Emits {A : Type} (op : Walk Unit) (enc : A → List Event) : Prop :=
  ∀ {c d}, op.run c = some ((),d) → ∃ a, Delta c d (enc a)

private theorem repeat_emits {A : Type} {op : Walk Unit} {enc : A → List Event}
    (one : Emits op enc) (n : Nat) {c d : Cursor}
    (h : (TapeSchedule.repeatWalk n op).run c = some ((),d)) :
    ∃ xs : List A, xs.length = n ∧ Delta c d (xs.flatMap enc) := by
  have go (i count : Nat) {c : Cursor} (h : (do
      for _ in List.range' i count do op : Walk Unit).run c = some ((),d)) :
      ∃ xs : List A, xs.length = count ∧ Delta c d (xs.flatMap enc) := by
    induction count generalizing i c with
    | zero =>
      simp only [List.range'_zero,List.forIn_nil,pure_bind,StateT.run_pure] at h
      exact ⟨[],rfl,by simp [Delta,(Prod.mk.inj (Option.some.inj h)).2]⟩
    | succ n ih =>
      simp only [List.range'_succ,List.forIn_cons,bind_assoc,pure_bind] at h
      obtain ⟨_,b,step,later⟩ := steps h
      obtain ⟨x,eq⟩ := one step
      obtain ⟨xs,len,rest⟩ := ih (i+1) later
      exact ⟨x::xs,by simp [len],by simpa only [List.flatMap_cons] using eq.then_ rest⟩
  apply go 0
  simpa only [TapeSchedule.repeatWalk,_root_.Std.Legacy.Range.forIn_eq_forIn_range',
    _root_.Std.Legacy.Range.size,Nat.sub_zero,Nat.add_sub_cancel,Nat.div_one] using h

private theorem fail (c : Cursor) : (failure : Walk Unit).run c = none := rfl

private theorem one_scalar : Emits readScalar (fun x => [.value x]) := by
  intro c d h
  by_cases fits : 24 ≤ c.front.length
  · simp [readScalar,takeFront,guard,fits] at h
    subst d
    exact ⟨_,Delta.one rfl⟩
  · simp [readScalar,takeFront,guard,fits,fail] at h

theorem values {n : Nat} {c d : Cursor} (h : (readScalars n).run c = some ((),d)) :
    ∃ xs : Point, xs.length = n ∧ Delta c d (xs.map Event.value) := by
  obtain ⟨xs,len,eq⟩ := repeat_emits one_scalar n h
  refine ⟨xs,len,?_⟩
  rw [← List.flatMap_singleton' (xs.map Event.value),List.flatMap_map]
  exact eq

theorem draws (n : Nat) (c : Cursor) :
    ∃ xs : Point, xs.length = n ∧ Delta c (TapeOod.draws n c) (xs.map Event.challenge) := by
  induction n generalizing c with
  | zero => exact ⟨[],rfl,by simp [TapeOod.draws,Delta]⟩
  | succ n ih =>
    obtain ⟨xs,len,rest⟩ := ih (TapeOod.advance c)
    have h : ∃ x, Delta c (TapeOod.advance c) [.challenge x] := ⟨_,Delta.one rfl⟩
    obtain ⟨x,eq⟩ := h
    exact ⟨x::xs,by simp [len],eq.then_ rest⟩

theorem opening {n : Nat} {c d : Cursor} {root : Bytes}
    (h : (TapeOod.opening n).run c = some (root,d)) :
    ∃ xs : Point, ∃ x, xs.length = n ∧
      Delta c d (.digest root :: (xs.map Event.challenge ++ [.value x])) := by
  rw [TapeOod.opening_run] at h
  split at h
  · obtain ⟨rfl,rfl⟩ := Prod.mk.inj (Option.some.inj h)
    obtain ⟨xs,len,eq⟩ := draws n (TapeOod.rootState c)
    have digest : Delta c (TapeOod.rootState c) [.digest (c.front.take 32)] := Delta.one rfl
    exact ⟨xs,_,len,digest.then_ (eq.then_ (Delta.one rfl))⟩
  · contradiction

def encode (r : Round) : List Event := [.value r.a,.value r.c,.challenge r.t]

private theorem single : Emits (do readScalars 2; draw 1) encode := by
  intro c d h
  obtain ⟨_,b,step,later⟩ := steps h
  obtain ⟨xs,len,eq⟩ := values step
  rw [TapeOod.draw_run] at later
  obtain ⟨ys,size,draw⟩ := draws 1 b
  rw [(Prod.mk.inj (Option.some.inj later)).2] at draw
  obtain ⟨a,y,rfl⟩ := List.length_eq_two.mp len
  obtain ⟨t,rfl⟩ := List.length_eq_one_iff.mp size
  exact ⟨⟨a,y,t⟩,eq.then_ draw⟩

theorem rounds_two {n : Nat} {c d : Cursor}
    (h : (rounds n 2).run c = some ((),d)) :
    ∃ xs : List Round, xs.length = n ∧ Delta c d (xs.flatMap encode) := by
  apply repeat_emits single n
  simpa only [rounds,TapeSchedule.repeatWalk,bind_assoc,pure_bind] using h

end Compact.Portable.WhirTape
