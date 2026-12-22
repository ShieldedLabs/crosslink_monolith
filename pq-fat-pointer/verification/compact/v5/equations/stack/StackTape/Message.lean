module
public import StackTape.Shape

/-! Recover the native words of a structurally complete sumcheck trace.
    This uses the translated reader to establish representability.
    It does not add reads to the verifier on rejecting branches. -/
@[expose] public section
namespace RustStackTape
open Aeneas Aeneas.Std Result WP FlatSpec FlatProtocol
open Compact.Portable Compact.Portable.NativeInitial
open RustStackIntro (Message refEvent)
open RustReduction (value)
set_option maxHeartbeats 1350000

def word (v : ReaderNonce.E) : ops.F192 := ⟨v.c0,v.c1,v.c2⟩

theorem word_value (v : ReaderNonce.E) : value (word v) = ReaderNonce.scalar v :=
  WhirFlow.agreement v

def words (v : ops.F192) : ops.E := ⟨v.c0,v.c1,v.c2⟩

theorem converted (v : ops.F192) : from_scalar (words v) = ok v := by
  cases v
  rfl

variable {raw : Bytes} {last : Cursor} {t : ReaderNonce.T} {rest : List Event} {x : ops.F192}

theorem drawn (h : Pending raw last t (.challenge (value x) :: rest)) :
    ∃ u, ops.Transcript.sample t = ok (words x,u) ∧ Pending raw last u rest := by
  obtain ⟨v,u,run,eq,post⟩ := h.sample
  have same := RustReduction.value_injective ((word_value v).trans eq)
  subst x
  refine ⟨u,?_,post⟩
  rw [ops.Transcript.sample,run,bind_ok]
  rfl

theorem read (h : Pending raw last t (.value (value x) :: rest)) :
    ∃ u, ops.Transcript.next_scalar t = ok (.Ok (words x),u) ∧ Pending raw last u rest := by
  obtain ⟨v,u,run,eq,post⟩ := h.value
  have same := RustReduction.value_injective ((word_value v).trans eq)
  subst x
  refine ⟨u,?_,post⟩
  rw [ops.Transcript.next_scalar,run,bind_ok]
  rfl

def choices (xs : List ops.F192) : List Event := (xs.map value).map Event.challenge

private theorem typed_choices (xs : Algebra.Point)
    (pending : Pending raw last t (xs.map Event.challenge ++ rest)) :
    ∃ picks : List ops.F192, ∃ u, picks.map value = xs ∧ Pending raw last u rest := by
  induction xs generalizing t with
  | nil => exact ⟨[],t,rfl,pending⟩
  | cons x xs ih =>
    obtain ⟨y,u,_,eq,post⟩ := Pending.sample pending
    obtain ⟨picks,next,same,done⟩ := ih post
    exact ⟨word y :: picks,next,by rw [List.map_cons,word_value,eq,same],done⟩

private theorem typed_rows (rows : List Row)
    (pending : Pending raw last t (rows.flatMap events)) :
    ∃ ms : List Message, ms.length = rows.length ∧ ms.flatMap refEvent = rows.flatMap events := by
  induction rows generalizing t with
  | nil => exact ⟨[],rfl,rfl⟩
  | cons r rows ih =>
    obtain ⟨a,_,_,ha,h⟩ := Pending.value pending
    obtain ⟨b,_,_,hb,h⟩ := Pending.value h
    obtain ⟨c,_,_,hc,h⟩ := Pending.value h
    obtain ⟨s,_,_,hs,h⟩ := Pending.sample h
    obtain ⟨tail,len,eq⟩ := ih h
    refine ⟨⟨word a,word b,word c,word s⟩ :: tail,by simp [len],?_⟩
    simp only [List.flatMap_cons,eq,refEvent,events,word_value,ha,hb,hc,hs]

def trace (rho : ops.F192) (xs : List ops.F192) (ms : List Message) : List Event :=
  .challenge (value rho) :: (choices xs ++ ms.flatMap refEvent)

theorem typed (rho : Scalar) (xs : Algebra.Point) (rows : List Row)
    (pending : Pending raw last t (emitted rho xs rows)) :
    ∃ r, ∃ picks : List ops.F192, ∃ msgs : List Message,
      picks.length = xs.length ∧ msgs.length = rows.length ∧
      trace r picks msgs = emitted rho xs rows := by
  obtain ⟨v,_,_,eq,h⟩ := Pending.sample pending
  obtain ⟨picks,_,same,q⟩ := typed_choices xs h
  obtain ⟨msgs,size,done⟩ := typed_rows rows q
  refine ⟨word v,picks,msgs,by rw [←same,List.length_map],size,?_⟩
  rw [trace,choices,same,done,word_value,eq,emitted]

variable {k : Nat} {seed root : Bytes} {earlier : List Event} {b : Cursor} {digest : Root}
    {z : alloc.vec.Vec ReaderNonce.E} {y : ReaderNonce.E}

theorem prepared (h : Observed k seed raw root earlier digest z y b last rest)
    (live : Live raw t b) :
    ∃ rho, ∃ picks : List ops.F192, ∃ msgs : List Message, ∃ middle tail,
      picks.length = (shape k).logCalls ∧ msgs.length = (shape k).logCalls ∧
      Cut (shape k) b last middle rest (trace rho picks msgs) tail ∧
      Pending raw middle t (trace rho picks msgs) := by
  obtain ⟨x,xs,rows,middle,tail,size,count,cut⟩ := split_at h
  have pending : Pending raw middle t (emitted x xs rows) := ⟨b,live,cut.reached⟩
  obtain ⟨rho,picks,msgs,n,m,eq⟩ := typed x xs rows pending
  exact ⟨rho,picks,msgs,middle,tail,n.trans size,m.trans count,eq.symm ▸ cut,eq.symm ▸ pending⟩

end RustStackTape
