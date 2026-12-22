module
import all Init.Control.State
import all Init.Control.Option
public import ReaderScalars

/-!
Relate the extracted bulk loop to the independent scalar walk on the
unread proof window. No count-sized allocation on truncated inputs.
-/
@[expose] public section
namespace Compact.Portable.ReaderTranscript
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol TapeBuffer RustNonce ReaderNonce
set_option maxHeartbeats 700000

/-- A conservative reserve on the incoming state. At most one scalar
    can be appended per 24 remaining bytes, even on a short proof.
    The strict bound also permits the final unsuccessful call. -/
def LogBound (t : T) : Prop :=
  t.read.scalars.val.length + (bytes t.proof).length / 24 < Usize.max

theorem Started.logBound {p : Slice U8} {iv seed : Root} {checked : Bool} {t : T}
    (h : Started p iv seed checked t) : LogBound t := by
  have cap : 0 < Usize.max := by scalar_tac
  obtain ⟨eq,_,_,entries,_⟩ := h
  unfold LogBound
  rw [eq,entries,List.length_nil,bytes_length]
  have := p.property
  omega

theorem LogBound.room {t : T} (h : LogBound t) : Space t := by
  unfold Space
  unfold LogBound at h
  omega

structure Logged (t u : T) (xs : List E) : Prop where
  entries : u.read.scalars.val = t.read.scalars.val ++ xs
  paths : u.read.openings = t.read.openings
  counter : u.path_bytes = t.path_bytes
  mode : u.checked = t.checked

theorem Logged.nil (t : T) : Logged t t [] :=
  ⟨(List.append_nil _).symm,rfl,rfl,rfl⟩

theorem Logged.cons {t u v : T} {x : E} {xs : List E}
    (first : Logged t u [x]) (rest : Logged u v xs) : Logged t v (x::xs) :=
  ⟨by rw [rest.entries,first.entries,List.append_assoc]; rfl,
    rest.paths.trans first.paths,rest.counter.trans first.counter,rest.mode.trans first.mode⟩

private theorem one (t : T) (s : Sponge) (rep : Represents t.sponge.state s)
    (fresh : t.sponge.ground = none) (cap : LogBound t) :
    transcript.Transcript.next_scalar t ⦃ out =>
      match out.1 with
      | .Ok x => Logged t out.2 [x] ∧ LogBound out.2
      | .Err e => e = .ProofExhausted ∧ Logged t out.2 [] ∧
          (bytes t.proof).length < 24 ∧
          bytes out.2.proof = (bytes t.proof).drop (8 * ((bytes t.proof).length / 8)) ⦄ := by
  obtain ⟨⟨o,rest⟩,read,shape⟩ := found (TapeScalar.exact_read t.proof)
  cases o with
  | none =>
    rw [scalar_short _ _ (next_short _ _ read),spec_ok]
    split at shape
    · simp [TapeScalar.decode] at shape
    · refine ⟨rfl,⟨(List.append_nil _).symm,rfl,rfl,rfl⟩,by omega,?_⟩
      have used : TapeScalar.shortUsed (bytes t.proof).length = 8 * ((bytes t.proof).length / 8) := by
        unfold TapeScalar.shortUsed
        split_ifs <;> omega
      rw [← used]
      exact congrArg Prod.snd shape
  | some x =>
    have length : 24 ≤ (bytes t.proof).length ∧ bytes rest = (bytes t.proof).drop 24 := by
      split at shape
      · exact ⟨by assumption,congrArg Prod.snd shape.1⟩
      · simp [TapeScalar.decode] at shape
    obtain ⟨v,push,entries⟩ := found (alloc.vec.Vec.push_spec t.read.scalars (fieldOf x) cap.room)
    obtain ⟨b,step,_⟩ := found (observe_portable _ _ rep _ x 1 (.inl rfl)
      (TapeBufferReader.encode_exact _ _))
    rw [scalar_full _ _ _ _ (next_full _ _ _ _ read push)
      (ReaderNonce.observe t.sponge (fieldOf x) b fresh step),spec_ok]
    refine ⟨⟨entries,rfl,rfl,rfl⟩,?_⟩
    change v.val.length + (bytes rest).length / 24 < Usize.max
    rw [entries,List.length_append,length.2,List.length_drop]
    unfold LogBound at cap
    have := length.1
    simp only [List.length_cons,List.length_nil]
    omega

private def walk (i n : Nat) : Walk Unit := do
  for _ in List.range' i n do readScalar

private theorem walk_step (i n : Nat) (c : Cursor) :
    (walk i (n+1)).run c =
      (readScalar.run c).bind (fun p => (walk (i+1) n).run p.2) := by
  unfold walk
  simp only [List.range'_succ,List.forIn_cons,bind_assoc,pure_bind]
  rfl

private theorem fail_walk (c : Cursor) : (failure : Walk Unit).run c = none := rfl

private theorem consume (n : Nat) (c d : Cursor) (ready : TapeSchedule.Ready (24*(n+1)) c)
    (run : readScalar.run c = some ((),d)) : TapeSchedule.Ready (24*n) d := by
  by_cases fits : 24 ≤ c.front.length
  · simp [readScalar,takeFront,guard,fits] at run
    subst d
    obtain ⟨budget,cap,empty⟩ := ready
    refine ⟨?_,?_,empty⟩
    · simp only [List.length_drop]
      rcases budget with ok | noBack
      · exact .inl (by omega)
      · exact .inr noBack
    · simp only [List.length_drop]; omega
  · simp [readScalar,takeFront,guard,fits,fail_walk] at run

/-- Success appends the same ordered values to the result and the native
    log. The reference event list is in reverse chronological order.
    On truncation, every complete scalar is logged, every complete
    machine word is consumed and the final partial word is left unread. -/
def BatchExit (t : T) (c : Cursor) (n : Nat) (acc : List E)
    (run : Option (Unit × Cursor)) (out : Reply (List E)) : Prop :=
  match out.1 with
  | .Err e => e = .ProofExhausted ∧ run = none ∧
      ∃ xs, xs.length < n ∧ Logged t out.2 xs ∧ xs.length = c.front.length / 24 ∧
        bytes out.2.proof = c.front.drop (8 * (c.front.length / 8))
  | .Ok values =>
      ∃ xs d, xs.length = n ∧ values = acc ++ xs ∧ Logged t out.2 xs ∧
        run = some ((),d) ∧ Window out.2 d ∧ LogBound out.2 ∧
        d.events = (xs.reverse.map (fun x => Event.value (scalar x))) ++ c.events

private theorem repeat_window (t : T) (c : Cursor) (w : Window t c) (cap : LogBound t)
    (n i : Nat) (ready : TapeSchedule.Ready (24*n) c) (acc : List E) :
    repeatRead n t acc ⦃ out => BatchExit t c n acc ((walk i n).run c) out ⦄ := by
  induction n generalizing t c i acc with
  | zero =>
    rw [repeatRead,spec_ok]
    exact ⟨[],c,rfl,(List.append_nil _).symm,Logged.nil _,rfl,w,cap,rfl⟩
  | succ n ih =>
    have budget : TapeSchedule.Ready 24 c := ready.weaken (by omega)
    obtain ⟨⟨r,u⟩,eq,h⟩ := found (one t c.sponge w.ready (w.clear budget) cap)
    have sim := value_window t c w budget cap.room
    rw [eq,spec_ok] at sim
    rw [walk_step,repeatRead]
    cases r with
    | Err e =>
      have stop : readScalar.run c = none := by
        simpa [valueView,PhysicalTape.Related,joinResult] using sim
      simp [stop,eq,spec_ok]
      obtain ⟨err,log,short,rest⟩ := h
      have unread := w.unread
      have empty : c.back = [] := by
        rcases budget.budget with enough | empty
        · rw [unread,List.length_append] at short
          omega
        · exact empty
      simp only [empty,List.reverse_nil,List.append_nil] at unread
      rw [unread] at short rest
      exact ⟨err,rfl,[],by simp,log,by simp; omega,rest⟩
    | Ok x =>
      change PhysicalTape.Related (some ((),physical u empty (.value (scalar x) :: c.events)))
        (joinResult (readScalar.run c)) at sim
      obtain ⟨d,run,window,hist⟩ := resume sim
      have next := ih u d window h.2 (i+1) (consume n c d ready run) (acc ++ [x])
      simp [eq,run]
      apply spec_mono next
      rintro ⟨status,v⟩ post
      cases status with
      | Err e =>
        obtain ⟨err,stop,xs,len,log,num,rest⟩ := post
        have fits : 24 ≤ c.front.length := by
          by_contra bad
          simp [readScalar,takeFront,guard,bad,fail_walk] at run
        simp [readScalar,takeFront,guard,fits] at run
        subst d
        simp only [List.length_drop,List.drop_drop] at num rest
        refine ⟨err,stop,x::xs,by simp [len],Logged.cons h.1 log,?_,?_⟩
        · rw [List.length_cons]; omega
        · rw [rest]; congr 1; omega
      | Ok values =>
        obtain ⟨xs,z,len,result,log,done,win,room,events⟩ := post
        refine ⟨x::xs,z,by simp [len],?_,Logged.cons h.1 log,done,win,room,?_⟩
        · simp [result]
        · simp [events,←hist]

private theorem erase_spec {p : Result (Reply (alloc.vec.Vec E))}
    {P : Reply (List E) → Prop} (h : eraseVec p ⦃ P ⦄) :
    p ⦃ out => P (listResult out) ⦄ := by
  cases p using Result.cases with
  | ret out => simpa [eraseVec,spec_ok] using h
  | vis => simp [eraseVec] at h
  | div => simp [eraseVec] at h

theorem scalars_window (t : T) (c : Cursor) (w : Window t c) (cap : LogBound t)
    (n : Usize) (ready : TapeSchedule.Ready (24*n.val) c) :
    transcript.Transcript.next_scalars t n ⦃ out =>
      BatchExit t c n.val [] ((readScalars n.val).run c) (listResult out) ⦄ := by
  have h := repeat_window t c w cap n.val 0 ready []
  rw [← scalars_repeat] at h
  unfold readScalars
  unfold walk at h
  simp only [_root_.Std.Legacy.Range.forIn_eq_forIn_range',_root_.Std.Legacy.Range.size,
    Nat.sub_zero,Nat.add_sub_cancel,Nat.div_one]
  exact erase_spec h


private theorem walk_fits (i n : Nat) (c : Cursor) :
    ((walk i n).run c).isSome = true ↔ 24*n ≤ c.front.length := by
  induction n generalizing i c with
  | zero => simp [walk]
  | succ n ih =>
    rw [walk_step]
    by_cases enough : 24 ≤ c.front.length
    · have first : readScalar.run c = some ((),TapeOod.valueState c) := by
        simp [readScalar,takeFront,guard,enough,TapeOod.valueState]
      rw [first,Option.bind_some,ih]
      simp only [TapeOod.valueState,List.length_drop]
      omega
    · simp [readScalar,takeFront,guard,enough,fail_walk]
      omega

/-- Every unsupported truncation returns the exact reader error. The
    product below is mathematical, never a machine byte-count allocation. -/
theorem scalars_fit (t : T) (c : Cursor) (w : Window t c) (cap : LogBound t)
    (n : Usize) (ready : TapeSchedule.Ready (24*n.val) c) :
    transcript.Transcript.next_scalars t n ⦃ out =>
      match out.1 with
      | .Ok values => 24*n.val ≤ c.front.length ∧ values.val.length = n.val
      | .Err e => c.front.length < 24*n.val ∧ e = .ProofExhausted ⦄ := by
  have fits : ((readScalars n.val).run c).isSome = true ↔ 24*n.val ≤ c.front.length := by
    simpa only [walk,readScalars,_root_.Std.Legacy.Range.forIn_eq_forIn_range',
      _root_.Std.Legacy.Range.size,Nat.sub_zero,Nat.add_sub_cancel,Nat.div_one] using walk_fits 0 n.val c
  apply spec_mono (scalars_window t c w cap n ready)
  rintro ⟨val | err,u⟩ post
  · obtain ⟨xs,d,len,eq,_,run,_⟩ := post
    exact ⟨fits.mp (by rw [run]; rfl),(congrArg List.length eq).trans len⟩
  · obtain ⟨e,stop,_⟩ := post
    exact ⟨Nat.lt_of_not_ge (fun h => by simpa [stop] using fits.mpr h),e⟩
end Compact.Portable.ReaderTranscript
