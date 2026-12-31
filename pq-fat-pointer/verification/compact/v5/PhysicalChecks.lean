module
import all Init.Control.State
import all Init.Control.Option
import all PhysicalTape
import all TapeSchedule
public import PhysicalTape

/-!
Verification of the nonce, cached draw and all sampled positions.
Authentication uses the independent Merkle traversal with the same
back-cursor cuts. No BLAKE3 search or hardware implementation is assumed.
-/
@[expose] public section
namespace Compact.Portable.PhysicalChecks
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatProtocol TapeBuffer PhysicalTape
set_option maxHeartbeats 700000

/-- Verify the two zero high limbs, absorb the tagged nonce and check the
    17 low bits of the fourth output word. Cache the mixed challenge. -/
def nonce : Program Unit := fresh <| primitive fun t => do
  let read ← RustRoster.tape_scalar t.reader.tail
  match read.1 with
  | none => ok none
  | some x =>
    let w := TapeDigest.triple x
    if w.2.1 = 0 ∧ w.2.2 = 0 then
      let a ← RustRoster.tape_absorb portable t.reader.buffer (TapeBufferReader.encode x 4)
      let raw ← RustRoster.tape_squeeze portable a
      let q := mix (rootBytes raw.1)
      if q.2 % 131072 == 0 then
        ok (some ((),⟨⟨read.2,raw.2,.nonce w.1 :: t.reader.events⟩,t.back,some q.1⟩))
      else ok none
    else ok none

private theorem fail_walk (c : Cursor) : (failure : Walk Unit).run c = none := rfl

private theorem nonce_run (c : Cursor) :
    grind.run c =
      if 24 ≤ c.front.length then
        if low 24 c.front < 2^64 then
          let z := squeeze (absorb c.sponge (c.front.take 24) 4)
          if z.2.1 % 131072 == 0 then
            some ((),⟨c.front.drop 24,c.back,z.2.2,.nonce (low 8 c.front) :: c.events,some z.1⟩)
          else none
        else none
      else none := by
  by_cases fits : 24 ≤ c.front.length
  · simp [grind,takeFront,guard,fits,low,List.take_take]
    split <;> simp [fail_walk]
    split <;> simp [fail_walk]
  · simp [grind,takeFront,guard,fits,fail_walk]

theorem nonce_exact : Clean nonce grind := by
  apply checked
  intro t s rep _
  rw [exec_primitive,nonce_run]
  apply spec_bind (TapeScalar.scalar t.reader.tail)
  rintro ⟨o,tail⟩ h
  by_cases fits : 24 ≤ (bytes t.reader.tail).length
  · rw [TapeScalar.complete _ fits] at h
    rcases o with _ | x
    · simp [TapeScalar.decode] at h
    simp only [TapeScalar.decode,Option.map_some,Prod.mk.injEq,Option.some.injEq] at h
    change TapeDigest.triple x = TapeScalar.limbs (bytes t.reader.tail) ∧ bytes tail = _ at h
    have width := TapeScalar.nonce_width (bytes t.reader.tail)
    have contents := TapeOod.scalar_bytes _ fits
    simp only [view,fits,ite_true,h.1,width]
    split
    · rename_i narrow
      apply spec_bind (observe_portable _ _ rep _ x 4 (.inr rfl)
        (TapeBufferReader.encode_exact _ _))
      rintro a ⟨_,ready⟩
      rw [h.1,contents] at ready
      apply spec_bind (squeeze_portable _ _ ready)
      rintro ⟨raw,b⟩ ⟨mixEq,last⟩
      change mix (rootBytes raw) = _ at mixEq
      simp only [mixEq]
      split
      · rename_i accepted
        apply (spec_ok _).mpr
        refine ⟨_,last,?_⟩
        simp only [view,TapeScalar.limbs,h.2,narrow,accepted,ite_true]
      · rename_i rejected
        simp only [spec_ok,Related,narrow,ite_true,rejected,Bool.false_eq_true,ite_false]
    · rename_i wide
      simp only [spec_ok,Related,wide,ite_false]
  · rw [TapeScalar.partial_read _ (by omega)] at h
    cases o with
    | some => simp [TapeScalar.decode] at h
    | none => simp [view,Related,fits,-bytes_length]


def positions (v : FlatProtocol.Level) : Program (List Nat) := do
  guard (v.depth > 0 && v.depth ≤ 64)
  let batch := 192 / v.depth
  let mut result := []
  for _ in [:(v.count + batch - 1)/batch] do
    let x ← sample
    for i in [:batch] do result := ((x >>> (i*v.depth)) % 2^v.depth) :: result
  return result.reverse.take v.count

theorem positions_exact (v : FlatProtocol.Level) : Sim (positions v) (FlatProtocol.positions v) := by
  unfold positions FlatProtocol.positions
  simp only [_root_.Std.Legacy.Range.forIn_eq_forIn_range']
  refine both (sim_guard _) (fun _ => both (sim_loop ?_) (fun _ => constant _))
  intro i xs
  exact both sample_exact (fun _ =>
    both (sim_loop (fun _ _ => constant _)) (fun _ => constant _))


abbrev BackRead := Slice U8 → Result (Option (Bytes × Slice U8))

def BackLaw (op : BackRead) (n : Nat) : Prop :=
  ∀ p, op p ⦃ out => out.map (fun z => (z.1,bytes z.2)) = TapeCursor.cutBack (bytes p) n ⦄

def row (n : Nat) : BackRead := fun p => do
  if small : n ≤ Usize.max then
    let out ← RustRoster.tape_back p (machine n small)
    ok (out.map (fun z => (bytes z.1,z.2)))
  else ok none

def sibling : BackRead := fun p => do
  let out ← RustRoster.tape_sibling p
  ok (out.map (fun z => (bytes z.1.to_slice,z.2)))

theorem row_law (n : Nat) : BackLaw (row n) n := by
  intro p
  unfold row
  split
  · rename_i small
    apply spec_bind (TapeCursor.back p (machine n small))
    intro out eq
    cases out <;> rw [spec_ok] <;> exact eq
  · rename_i huge
    have short : ¬ n ≤ (bytes p).length := by
      rw [bytes_length]
      exact fun h => huge (h.trans p.property)
    simp only [spec_ok,TapeCursor.cutBack,short,ite_false,Option.map_none]

theorem sibling_law : BackLaw sibling 32 := by
  intro p
  unfold sibling
  apply spec_bind (TapeDigest.sibling p)
  intro out eq
  cases out <;> rw [spec_ok] <;> exact eq

def back (op : BackRead) : Program Bytes := primitive fun t => do
  let x ← op t.back
  ok (x.map fun z => (z.1,{t with back := z.2}))

theorem back_exact {op : BackRead} {n : Nat} (law : BackLaw op n) :
    Sim (back op) (takeBack n) := by
  intro t s rep
  rw [back,exec_primitive]
  apply spec_bind (law t.back)
  intro out eq
  rw [spec_ok]
  unfold TapeCursor.cutBack at eq
  split at eq
  · rename_i enough
    rcases out with _ | ⟨d,r⟩
    · contradiction
    simp only [Option.map_some,Option.some.injEq,Prod.mk.injEq] at eq
    refine ⟨s,rep,?_⟩
    simp [takeBack,guard,view,List.take_reverse,List.drop_reverse,eq.1,eq.2,enough,-bytes_length]
  · rename_i short
    cases out with
    | some => contradiction
    | none =>
      simp [Related,takeBack,guard,view,short,fail_walk,-bytes_length]


private theorem map_rule {α β} {xs : List α} {f : α → Program β} {g : α → Walk β}
    (h : ∀ a, Sim (f a) (g a)) : Sim (xs.mapM f) (xs.mapM g) := by
  induction xs with
  | nil =>
    rw [List.mapM_nil,List.mapM_nil]
    exact constant _
  | cons a xs ih =>
    rw [List.mapM_cons,List.mapM_cons]
    exact both (h a) (fun _ => both ih (fun _ => constant _))

def lookup {α} (x : Option α) : Program α := primitive fun t => ok (x.map (·,t))

private theorem lookup_exact {α} (x : Option α) : Sim (lookup x) (liftM x) := by
  intro t s rep
  rw [lookup,exec_primitive,spec_ok]
  cases x with
  | some a => exact ⟨s,rep,rfl⟩
  | none => rfl

def record (e : Event) : Program Unit := primitive fun t =>
  ok (some ((),{t with reader := {t.reader with events := e :: t.reader.events}}))

private theorem record_exact (e : Event) :
    Sim (record e) (modify fun c => {c with events := e :: c.events}) := by
  intro t s rep
  rw [record,exec_primitive,spec_ok]
  exact ⟨s,rep,rfl⟩

/-- Visit known nodes in ascending order. Read the missing sibling of
    each unpaired node exactly once. -/
def parents (nodes : List (Nat × Bytes)) : Program (List (Nat × Bytes)) := do
  let mut prev : Option Nat := none
  let mut acc := []
  for ((i,node),j) in nodes.zipIdx do
    if prev == some (i/2) then continue
    prev := some (i/2)
    let sibling ← match nodes[j+1]? with
      | some (idx, val) => if idx == (i ^^^ 1) then pure val else back sibling
      | none => back sibling
    let pair := if i % 2 == 0 then node ++ sibling else sibling ++ node
    acc := (i/2, Hash.hash "WHIR/node" pair) :: acc
  return acc.reverse

def openRows (v : FlatProtocol.Level) (root : Bytes) (initial : Bool) (qs : List Nat) : Program Unit := do
  let mut leaves := []
  let mut rows := []
  for q in (qs.mergeSort (· ≤ ·)).eraseDups do
    let row ← back (row (8*v.words))
    let image := if initial then List.replicate (8*(64-v.words)) 0 ++ row else row
    leaves := (q, Hash.hash "WHIR/leaf" image) :: leaves
    rows := (q,row) :: rows
  let mut nodes := leaves.reverse
  for _ in [:v.depth] do nodes ← parents nodes
  guard (nodes == [(0,root)])
  let answers ← qs.mapM fun i => lookup (rows.lookup i)
  record (.opening v qs answers)

theorem parents_exact (nodes : List (Nat × Bytes)) :
    Sim (parents nodes) (FlatProtocol.parents nodes) := by
  unfold parents FlatProtocol.parents
  refine both (sim_loop ?_) (fun _ => constant _)
  rintro ⟨⟨i,node⟩,j⟩ ⟨prev,acc⟩
  dsimp only
  split
  · exact constant _
  · cases h : nodes[j+1]? with
    | none => exact both (back_exact sibling_law) (fun _ => constant _)
    | some x =>
      obtain ⟨idx,val⟩ := x
      dsimp only
      split
      · exact both (constant _) (fun _ => constant _)
      · exact both (back_exact sibling_law) (fun _ => constant _)

theorem rows_exact (v : FlatProtocol.Level) (root : Bytes) (first : Bool) (qs : List Nat) :
    Sim (openRows v root first qs) (FlatProtocol.openRows v root first qs) := by
  unfold openRows FlatProtocol.openRows
  simp only [_root_.Std.Legacy.Range.forIn_eq_forIn_range']
  refine both (sim_loop (fun _ _ =>
    both (back_exact (row_law _)) (fun _ => constant _))) ?_
  intro a
  refine both (sim_loop (fun _ _ =>
    both (parents_exact _) (fun _ => constant _))) ?_
  intro b
  exact both (sim_guard _) (fun _ =>
    both (map_rule (fun _ => lookup_exact _)) (fun _ => record_exact _))

end Compact.Portable.PhysicalChecks
