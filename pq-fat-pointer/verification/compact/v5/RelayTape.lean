module
import all TapeBufferReader
public import FullParent
public import CompositeKernel

/-!
A relay witness consists of the admitted bytes alone. Its transcript and
algebra verdict are recomputed. No event list or caller supplied acceptance
bit is an input to the relay condition below.
-/
@[expose] public section
namespace Compact.Pair.Relay
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatProtocol FlatContract Portable

set_option maxHeartbeats 750000

/-- Compute the statement seed over the three exact slices. The caller
    supplies no precomputed digest. An oversized prefix returns none. -/
def replay (st rows hints tail : Slice U8) : Result (Option (List Event)) := do
  let value ← RustRoster.statement_hash st rows hints
  match value with
  | none => ok none
  | some seed =>
    let k ← hints.len / 80#usize
    CompositeKernel.kernel.read k seed tail

theorem replay_exact (st rows hints tail : Slice U8) :
    replay st rows hints tail ⦃ out =>
    out = if (Standard.contents (st,rows,hints)).length ≤ cap then
      transcript ((bytes hints).length / 80) (bytes st ++ (bytes rows ++ bytes hints)) (bytes tail) else none ⦄ := by
  unfold replay
  split
  · rename_i len
    apply spec_bind (Standard.statement_hash st rows hints len)
    rintro _ ⟨seed,rfl,hs⟩
    step as ⟨k,hk⟩
    have count : k.val = (bytes hints).length / 80 := by
      rw [bytes_length]
      scalar_tac
    apply spec_mono (CompositeKernel.replay_exact k seed tail)
    intro out ho
    rw [ho,count,hs]
    rfl
  · rename_i big
    apply spec_bind (Standard.statement_hash_overflow st rows hints (Nat.lt_of_not_le big))
    rintro _ rfl
    exact (spec_ok _).mpr rfl

theorem events (i : Input) :
    replay i.st i.rows i.hints i.tail =
      ok (transcript i.s.signers.card
        (i.s.encode ++ (rosterBytes i.r ++ bytes i.hints)) (bytes i.tail)) := by
  obtain ⟨out,h,r⟩ := TapeBufferReader.found (replay_exact i.st i.rows i.hints i.tail)
  rw [ite_eq_left (show (Standard.contents (i.st,i.rows,i.hints)).length ≤ cap from input_cap i),
      i.count,i.statement,i.roster] at r
  rw [h,r]
  congr 2
  omega

/-- Replaying the actual computation, including eligibility checks in
    Input, leaves no externally supplied transcript or equation result. -/
def accepts (i : Input) : Prop :=
  Portable.complete CompositeKernel.kernel i.st i.rows i.hints i.tail = ok true

def opening (i : Input) (events : List Event) : Opening :=
  ⟨i.s, i.r, bytes i.hints, bytes i.tail, events⟩

/-- The event list in any normalized child witness must equal the complete
    result of replaying that child's physical reader from its own prefix. -/
theorem opened_iff (i : Input) (es : List Event) :
    (opening i es).Valid ↔ rosterDigest i.r = i.s.rosterRoot ∧
      replay i.st i.rows i.hints i.tail = ok (some es) ∧
      Compact.equations i.s i.r (bytes i.hints) es = true := by
  have bound := i.size
  rw [i.roster] at bound
  have bound' : 12 + (rosterBytes i.r ++ bytes i.hints ++ bytes i.tail).length ≤ cap := by omega
  rw [events i, Result.ok.injEq, Compact.equations, exhausted_iff]
  simp only [opening, Opening.Valid, Opening.payload, i.admissible, i.count, bound', true_and]

theorem accepts_iff (i : Input) :
    accepts i ↔ ∃ es, (opening i es).Valid := by
  obtain ⟨_,eq,rfl⟩ := TapeBufferReader.found (complete_spec CompositeKernel.kernel_laws i)
  have bound := i.size
  rw [i.roster] at bound
  have bound' : 12 + (rosterBytes i.r ++ bytes i.hints ++ bytes i.tail).length ≤ cap := by omega
  unfold accepts
  rw [eq, i.statement, i.roster]
  simp only [Result.ok.injEq, finish_iff i.s i.r _ _ i.count, opening, Opening.Valid,
    Opening.payload, i.admissible, i.count, bound', true_and]
  constructor
  · rintro ⟨root,es,rd,endOK⟩
    exact ⟨es,root,rd,endOK⟩
  · rintro ⟨es,root,rd,endOK⟩
    exact ⟨root,es,rd,endOK⟩

theorem unique (i : Input) {es fs : List Event}
    (a : (opening i es).Valid) (b : (opening i fs).Valid) : es = fs := by
  exact Option.some.inj (a.2.2.2.2.1.symm.trans b.2.2.2.2.1)

theorem exact_events (i : Input) :
    accepts i ↔ ∃! es, rosterDigest i.r = i.s.rosterRoot ∧
      replay i.st i.rows i.hints i.tail = ok (some es) ∧
      Compact.equations i.s i.r (bytes i.hints) es = true := by
  rw [accepts_iff]
  constructor
  · rintro ⟨es,h⟩
    exact ⟨es,(opened_iff i es).mp h,fun fs hf => unique i ((opened_iff i fs).mpr hf) h⟩
  · rintro ⟨es,h,_⟩
    exact ⟨es,(opened_iff i es).mpr h⟩

theorem materialize (w : Opening) (h : w.Valid) :
    ∃ i : Input, opening i w.events = w := by
  have limit : 1048576 ≤ Usize.max := by scalar_tac
  have bound := h.2.2.2.1
  rw [Opening.payload, List.length_append, List.length_append] at bound
  unfold cap at bound
  have a : w.statement.encode.length ≤ Usize.max := by rw [w.statement.encode_length]; omega
  have b : (rosterBytes w.rows).length ≤ Usize.max := by omega
  have c : w.hints.length ≤ Usize.max := by omega
  have d : w.tail.length ≤ Usize.max := by omega
  refine ⟨⟨packedSlice _ a, packedSlice _ b, packedSlice _ c, packedSlice _ d,
    w.statement,w.rows,?_,?_,h.1,?_,?_⟩,?_⟩
  · simp only [packed_eq,bytes_asSlice]
  · simp only [packed_eq,bytes_asSlice]
  · simpa only [packed_eq,bytes_asSlice] using h.2.2.1
  · simp only [packed_eq,bytes_asSlice, List.length_append, cap]
    omega
  · simp only [opening,packed_eq,bytes_asSlice]

def bound (i : Input) (st p : Bytes) : Prop :=
  st = bytes i.st ∧ ∃ b, p = encode b ∧ b.2.val = bytes i.rows ++ bytes i.hints ++ bytes i.tail

theorem bound_iff (i : Input) (st p : Bytes) (es : List Event) :
    bound i st p ↔ (opening i es).Matches st p := by
  rw [bound, i.statement, i.roster]
  rfl

theorem child (c : Config) (st p : Bytes) :
    Child c st p ↔ c = cfg ∧ ∃ i : Input, bound i st p ∧ accepts i := by
  rw [child_opening]
  constructor
  · rintro ⟨rfl,w,m,h⟩
    obtain ⟨i,eq⟩ := materialize w h
    exact ⟨rfl,i,(bound_iff i st p w.events).mpr (eq.symm ▸ m),
      (accepts_iff i).mpr ⟨w.events,by rwa [eq]⟩⟩
  · rintro ⟨rfl,i,m,h⟩
    obtain ⟨es,ok⟩ := (accepts_iff i).mp h
    exact ⟨rfl,opening i es,(bound_iff i st p es).mp m,ok⟩

theorem normalized (c : Config) (st : Bytes) :
    (∃ p, Child c st p) ↔ c = cfg ∧ ∃ i : Input, st = bytes i.st ∧ accepts i := by
  rw [Pair.normalized]
  constructor
  · rintro ⟨rfl,w,stEq,h⟩
    obtain ⟨i,eq⟩ := materialize w h
    refine ⟨rfl,i,?_,(accepts_iff i).mpr ⟨w.events,by rwa [eq]⟩⟩
    rw [i.statement]
    exact stEq.trans (congrArg (fun x : Opening => x.statement.encode) eq.symm)
  · rintro ⟨rfl,i,stEq,h⟩
    obtain ⟨es,ok⟩ := (accepts_iff i).mp h
    exact ⟨rfl,opening i es, stEq.trans i.statement, ok⟩

theorem claim (c : Config) (s : Public) :
    Claim c s ↔ c = cfg ∧ ∃ a b : Input, s.first = bytes a.st ∧ s.second = bytes b.st ∧
      accepts a ∧ accepts b := by
  constructor
  · rintro ⟨p,x,y⟩
    obtain ⟨rfl,a,sta,va⟩ := (normalized ..).mp ⟨_,x⟩
    obtain ⟨_,b,stb,vb⟩ := (normalized ..).mp ⟨_,y⟩
    exact ⟨rfl,a,b,sta,stb,va,vb⟩
  · rintro ⟨rfl,a,b,sta,stb,va,vb⟩
    obtain ⟨x,hx⟩ := (normalized cfg s.first).mpr ⟨rfl,a,sta,va⟩
    obtain ⟨y,hy⟩ := (normalized cfg s.second).mpr ⟨rfl,b,stb,vb⟩
    exact ⟨⟨x,y⟩,hx,hy⟩

open Portable.CallerCheck

/-- The recipient's two pins refer to the same statements as the two
    admitted private inputs, including a caller's optional bitmap pin. -/
theorem pinned {s : Public} {x y : Bytes} {l r : Bool}
    (ha : Pinned x l s.first) (hb : Pinned y r s.second) :
    (∃ p : Children, Intended x l cfg ⟨s.first, p.first⟩ ∧
      Intended y r cfg ⟨s.second, p.second⟩) ↔
    ∃ a b : Input, s.first = bytes a.st ∧ s.second = bytes b.st ∧
      accepts a ∧ accepts b := by
  rw [← Parent.pinned_children ha hb, claim]
  exact and_iff_right rfl

theorem translated (v f : Usize) (args s p t q : Slice U8) :
    RustRoster.check_children CompositeKernel.kernel v f args s p t q ⦃ yes =>
      yes = true ↔ Relation (config v f args) ⟨bytes s, bytes t⟩ ⟨bytes p, bytes q⟩ ⦄ :=
  Pair.translated CompositeKernel.kernel_laws v f args s p t q

end Compact.Pair.Relay
