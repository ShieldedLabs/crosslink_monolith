module
public import Eval.Key
@[expose] public section

namespace RustEval
open Aeneas Aeneas.Std Result ScalarBridge FatPointer Wiring
open scoped FlatTranspose
noncomputable section

/-- The inequalities are the safe dimensions of a projected Builder command.
They include zero-length copy and zero-length suffix. -/
inductive Command where
  | fix (i j : Idx) (v : U64) (hi : i.val < 561) (hj : j.val < 18)
  | key (i : Idx) (key : Key) (hi : i.val < 561)
  | zeros (i j : Idx) (hi : i.val < 561) (lo : 4 ≤ j.val) (hj : j.val ≤ 12)
  | copy (i j src n : Idx) (hi : i.val < 561) (hs : src.val < 561)
      (hn : n.val ≤ 4) (hb : j.val+n.val ≤ 18)

def invoke (s : Evaluation) : Command → Result Evaluation
  | .fix i j v .. => apply_fix s i j v
  | .key i k .. => apply_key s i k
  | .zeros i j .. => apply_zero s i j
  | .copy i j src n .. => apply_copy s i j src n

/-- Like FlatProtocol.Algebra.signature, a new rule is prepended. -/
def emit (xs : Tape) : Command → Tape
  | .fix i j v hi hj => .fix ⟨i.val,hi⟩ ⟨j.val,hj⟩ (embed v) :: xs
  | .key i k hi => batch (keys ⟨i.val,hi⟩ k) 0 xs
  | .zeros i j hi _ hj => batch (zeros ⟨i.val,hi⟩ j.val hj) 0 xs
  | .copy i j src n hi hs hn hb =>
      batch (copiesOf ⟨i.val,hi⟩ ⟨src.val,hs⟩ j.val n.val hn hb) 0 xs

def run (s : Evaluation) : List Command → Result Evaluation
  | [] => ok s
  | c :: cs => do
    let t ← invoke s c
    run t cs

theorem invoke_ok {r e : Row → E} {xs : Tape} {s : Evaluation} (h : Recorded r e xs s)
    (c : Command) : ∃ t, invoke s c = ok t ∧ Recorded r e (emit xs c) t := by
  cases c with
  | fix i j v hi hj => exact fix_ok h i j v hi hj
  | key i k hi => exact key_ok h i hi k
  | zeros i j hi lo hj => exact zero_ok h i j hi lo hj
  | copy i j src n hi hs hn hb => exact copy_ok h i j src n hi hs hn hb

theorem run_ok {r e : Row → E} {xs : Tape} {s : Evaluation} (h : Recorded r e xs s)
    (cs : List Command) : ∃ t, run s cs = ok t ∧ Recorded r e (cs.foldl emit xs) t := by
  induction cs generalizing xs s with
  | nil => exact ⟨_,rfl,h⟩
  | cons c cs ih =>
    obtain ⟨t,ht,rt⟩ := invoke_ok h c
    obtain ⟨u,hu,ru⟩ := ih rt
    exact ⟨u, by simp only [run,ht,bind_ok,hu], ru⟩

def initial (random eq diagonal : Grid) (key : Key) : Evaluation :=
  ⟨0,0,key,random,eq,diagonal,Std.Array.repeat _ Deferred.zero,Std.Array.repeat _ 0,
   Std.Array.repeat _ (Std.Array.repeat _ Deferred.zero),⟨Std.Array.repeat _ 0#u32,0#u32⟩⟩

theorem get_repeated {T : Type} {n : Idx} (v : T) (i : Fin n.val) :
    get (Std.Array.repeat n v) i = v := by
  simp only [get,Std.Array.repeat_val,List.getElem_replicate]

theorem init_ok (r e diag : Grid) (key : Key)
    (hd : ∀ i : Row, get diag i = get r i * get e i) :
    Recorded (get r) (get e) [] (initial r e diag key) := by
  refine ⟨⟨fun _ => rfl,fun _ => rfl,hd,?_,?_,?_⟩,?_⟩
  · intro b
    simp [initial,accounts,keyFixed,get_repeated,Deferred.finish_zero,stream]
    rfl
  · intro b
    simp [initial,accounts,keyOwn,get_repeated,stream]
  · intro k b
    simp only [initial,accounts,get_repeated,Deferred.finish_zero,stream]; rfl
  · simp only [initial,guard,stamped,List.reverse_nil,List.map_nil,List.foldl_nil,
      get_repeated,WireGuard.empty]
    rfl

theorem distinct_reverse (xs : Tape) : Wiring.Distinct xs.reverse ↔ Wiring.Distinct xs := by
  rw [Wiring.Distinct,Wiring.Distinct,List.pairwise_reverse]
  apply List.Pairwise.iff
  intro a b
  exact or_congr ne_comm ne_comm

theorem recorded_clear {r e : Row → E} {xs : Tape} {s : Evaluation} (h : Recorded r e xs s) :
    s.destinations.overlap = 0#u32 ↔ Wiring.Distinct xs := by
  rw [← distinct_reverse,← WireGuard.accepts_iff_distinct]
  change _ ↔ (stamped xs).overlap = 0#32
  rw [← h.tracked]
  constructor
  · intro hx
    change s.destinations.overlap.bv = _
    rw [hx]; rfl
  · intro hx
    apply UScalar.eq_of_val_eq
    exact congrArg BitVec.toNat hx

/-- Full 18-column scheduling and destination semantics, for every finite
sequence of bounded commands. The diagonal premise describes the three
input arrays of the Rust sink. -/
theorem schedule_correct (r e diag : Grid) (key : Key) (cs : List Command)
    (hd : ∀ i : Row, get diag i = get r i * get e i) :
    let xs := cs.foldl emit []
    ∃ s, run (initial r e diag key) cs = ok s ∧
      (s.destinations.overlap = 0#u32 ↔ Wiring.Distinct xs) ∧
      ∀ c : Col → E, dot c (accounts s).fixed = (dense (get r) c xs).constant ∧
        ∀ b, Wiring.finish (accounts s) c b = project (dense (get r) c xs) (get e) b := by
  obtain ⟨s,hs,h⟩ := run_ok (init_ok r e diag key hd) cs
  refine ⟨s,hs,recorded_clear h,?_⟩
  intro c
  have account : accounts s = stream (get r) (get e) (cs.foldl emit []) := by
    have hf := funext h.fixed
    have ho := funext h.own
    have hc := funext (fun k => funext (h.copies k))
    exact congr (congr (congrArg Stream.mk hf) ho) hc
  rw [account]
  exact ⟨constant_eq _ _ _ _, weight_eq _ _ _ _⟩
end
end RustEval
