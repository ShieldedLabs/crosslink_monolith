module
public import RustPhase
public import ReaderLevel

/-!
One extracted WHIR phase over arbitrary callbacks. The first callback error
returns the same error and updated state. No rejection is hidden in a guard
or turned into a machine failure. Only the final branch shifts a word.
-/
@[expose] public section
namespace Compact.Portable.PhasePlan
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP
open FlatProtocol
set_option maxHeartbeats 900000

abbrev Op (S E A : Type) := S → Result (core.result.Result A E × S)

variable {S E D Q A B : Type}

def ret (a : A) : Op S E A := fun s => ok (.Ok a,s)

/-- A successful reply resumes from its new state. Ordinary errors carry
    the state at failure. Outer Aeneas effects propagate through bind. -/
def chain (f : Op S E A) (k : A → Op S E B) : Op S E B := fun s => do
  let (a,t) ← f s
  match a with
  | .Ok x => k x t
  | .Err e => ok (.Err e,t)

theorem first_error (f : Op S E A) (k : A → Op S E B) (s t : S) (e : E)
    (err : f s = ok (.Err e,t)) : chain f k s = ok (.Err e,t) := by
  simp only [chain,err,bind_ok,uncurry_apply_pair]

variable (r : RustPhase.Reader S E D Q)

/-- The exact vector returned by positions is passed to the old root.
    The nonfinal extra draw occurs after positions and before the opening. -/
def opening (root : D) (d c w p : Usize) (last : Bool) : Op S E Unit :=
  chain (fun s => r.nonce s 17#u32) fun _ =>
  chain (fun s => r.positions s d c) fun qs t => do
    let u ← if last then ok t else r.draw_one t
    r.«open» u root d qs w p

theorem opening_eq (s : S) (root : D) (d c w p : Usize) (last : Bool) :
    RustPhase.opening r s root d c w p last = opening r root d c w p last s := by
  unfold RustPhase.opening opening chain
  apply congrArg (Aeneas.Std.bind (r.nonce s 17#u32))
  funext a
  rcases a with ⟨(_ | _),t⟩ <;> rfl

def phase (root : D) (schedule : RustLevel.Schedule) (count : Usize) : Op S E (Option D) :=
  let (f,n,d,w,p,last) := schedule
  chain (fun s => r.rounds s f 2#usize) fun _ =>
  if last then fun s => do
    let size ← 1#usize <<< n
    chain (fun t => r.values t size) (fun _ =>
      chain (opening r root d count w p true) (fun _ =>
        chain (fun t => r.rounds t n 2#usize) fun _ => ret none)) s
  else
    chain (fun t => r.block t n) fun next =>
    chain (opening r root d count w p false) fun _ => ret (some next)

/-- Unconditional equality. It covers arbitrary callbacks including
    their rejection payloads, state at failure and outer machine effects. -/
theorem run_eq (s : S) (root : D) (schedule : RustLevel.Schedule) (count : Usize) :
    RustPhase.run r s root schedule count = phase r root schedule count s := by
  obtain ⟨f,n,d,w,p,last⟩ := schedule
  cases last <;> simp only [RustPhase.run,uncurry_apply_pair,opening_eq,phase,chain,ret,ite_true,
    Bool.false_eq_true,ite_false]
  all_goals
    repeat' first
      | rfl
      | simp only [uncurry_apply_pair]
      | apply congrArg (Aeneas.Std.bind _)
        funext y
        try rcases y with ⟨(_ | _),t⟩

/-- The padded width is 64 exactly on the first phase. A final phase is
    strictly later, so it always authenticates the unpadded word count. -/
def Matches (v : FlatProtocol.Level) (schedule : RustLevel.Schedule) (count : Usize) : Prop :=
  let (f,n,d,w,p,last) := schedule
  f.val = v.folds ∧ n.val = v.remaining ∧ d.val = v.depth ∧ count.val = v.count ∧
    w.val = v.words ∧ p.val = (if v.folds == 6 then 64 else v.words) ∧ last = v.final ∧
    (v.final = true → v.folds ≠ 6 ∧
      (1#usize <<< n) ⦃ size => size.val = 2^v.remaining ⦄)

/-- A caller with a proved table entry only needs the padded width and
    the two elementary final-level facts. No Rust effect is assumed. -/
theorem of_unpack (data : RustLevel.Schedule) (count : Usize)
    (v : FlatProtocol.Level) (padded : Nat)
    (same : ReaderLevel.unpack count.val data = (v,padded))
    (pad : padded = if v.folds == 6 then 64 else v.words)
    (final : v.final = true → v.folds ≠ 6 ∧ v.remaining ≤ 5) :
    Matches v data count := by
  obtain ⟨f,n,d,w,p,last⟩ := data
  simp only [ReaderLevel.unpack,Prod.mk.injEq] at same
  obtain ⟨rfl,rfl⟩ := same
  refine ⟨rfl,rfl,rfl,rfl,rfl,pad,rfl,?_⟩
  intro h
  exact ⟨(final h).1,ReaderGeometry.shift n (by have h := (final h).2; dsimp at h; omega)⟩

theorem of_index (data : RustLevel.Schedule) (count : Usize)
    (g : Shape) (i : Nat) (v : FlatProtocol.Level)
    (range : 18 ≤ g.mu ∧ g.mu ≤ 30) (width : 1 ≤ g.lanes ∧ g.lanes ≤ 64)
    (atLevel : (levels g)[i]? = some v)
    (same : ReaderLevel.unpack count.val data = (v,if i = 0 then 64 else 48)) :
    Matches v data count := by
  obtain ⟨_,_,_,_,_,_,size⟩ := ReaderLevel.level_bounds g i v range width atLevel
  have len := (ReaderLevel.query_bounds g.mu range).1
  apply of_unpack data count _ _ same
  · simp only [levels,List.getElem?_map,List.getElem?_zipIdx] at atLevel
    cases hq : (queries g.mu)[i]? with
    | none => simp [hq] at atLevel
    | some c =>
      simp only [hq,Option.map_some,Nat.zero_add,Option.some.injEq] at atLevel
      subst v
      split <;> simp_all
  · intro final
    refine ⟨?_,(size final).1⟩
    simp only [levels,List.getElem?_map,List.getElem?_zipIdx] at atLevel
    cases hq : (queries g.mu)[i]? with
    | none => simp [hq] at atLevel
    | some c =>
      simp only [hq,Option.map_some,Nat.zero_add,Option.some.injEq] at atLevel
      subst v
      simp only [beq_iff_eq] at final
      simp only [ite_eq_right (show i ≠ 0 by omega)]
      decide

theorem indexed (mu lanes index length count : Usize) (g : Shape)
    (hm : mu.val = g.mu) (hw : lanes.val = g.lanes)
    (range : 18 ≤ g.mu ∧ g.mu ≤ 30) (width : 1 ≤ g.lanes ∧ g.lanes ≤ 64)
    (hl : length.val = (queries g.mu).length)
    (hq : (queries g.mu)[index.val]? = some count.val) :
    RustLevel.schedule mu lanes index length count ⦃ out =>
      ∃ v s, (levels g)[index.val]? = some v ∧ out = some s ∧ Matches v s count ⦄ := by
  apply spec_mono (ReaderLevel.schedule_indexed mu lanes index length count g hm hw range width hl hq)
  rintro out ⟨v,hv,eq⟩
  rcases out with _ | data
  · contradiction
  exact ⟨v,data,hv,rfl,of_index data count g _ v range width hv (Option.some.inj eq)⟩

end Compact.Portable.PhasePlan
