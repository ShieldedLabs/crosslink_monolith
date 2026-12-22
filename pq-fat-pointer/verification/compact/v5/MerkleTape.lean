module
import all Init.Control.State
import all Init.Control.Option
public import MerkleLoop

/-! Missing sibling reads on a represented single-slice transcript.
    Known peers consume no input. On a short read the completed prefix
    is still accounted for in the native state. -/
@[expose] public section
namespace Compact.Portable.ReaderMerkle
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec FlatProtocol RustNonce ReaderNonce ReaderTranscript MerkleFrontier
set_option maxHeartbeats 900000

def needed : List Request → Nat
  | [] => 0
  | r :: rs => if r.peer.isSome then needed rs else 32 + needed rs

def Budget (c : Cursor) (rs : List Request) : Prop :=
  needed rs ≤ c.back.length ∨ c.front = []

def afterBack (c : Cursor) (n : Nat) : Cursor := {c with back := c.back.drop n}

structure Progress (t : T) (c : Cursor) (n : Nat) (u : T) : Prop where
  window : Window u (afterBack c n)
  count : u.path_bytes.val = t.path_bytes.val + n
  bound : Bounded u
  sponge : u.sponge = t.sponge
  log : u.read = t.read
  mode : u.checked = t.checked

theorem Progress.zero (t : T) (c : Cursor) (w : Window t c) (bound : Bounded t) :
    Progress t c 0 t :=
  ⟨by simpa [afterBack] using w,rfl,bound,rfl,rfl,rfl⟩

theorem Progress.comp {t u z : T} {c : Cursor} {n m : Nat}
    (first : Progress t c n u) (next : Progress u (afterBack c n) m z) :
    Progress t c (n+m) z := by
  refine ⟨?_,?_,next.bound,next.sponge.trans first.sponge,
    next.log.trans first.log,next.mode.trans first.mode⟩
  · simpa [afterBack,List.drop_drop] using next.window
  · rw [next.count,first.count,Nat.add_assoc]

def readPairs (rs : List Request) : Walk (List Branch) :=
  rs.mapM (fill (takeBack 32))

def prepend (p : Branch) (tail : Option (List Branch × Cursor)) :=
  tail.map fun x => (p :: x.1,x.2)

theorem known_read (c : Cursor) (r : Request) (rs : List Request) (b : Bytes)
    (known : r.peer = some b) :
    (readPairs (r :: rs)).run c = prepend (orderPair r.number r.value b) ((readPairs rs).run c) := by
  simp only [readPairs,List.mapM_cons,fill,known,pure_bind,StateT.run_bind]
  cases h : (readPairs rs).run c <;> simp [readPairs] at h <;> rw [h] <;> rfl

theorem missing_read (c : Cursor) (r : Request) (rs : List Request)
    (missing : r.peer = none) :
    (readPairs (r :: rs)).run c = ((takeBack 32).run c).bind (fun y =>
      prepend (orderPair r.number r.value y.1) ((readPairs rs).run y.2)) := by
  simp only [readPairs,List.mapM_cons,fill,missing,LawfulMonad.bind_assoc,pure_bind]
  simp only [StateT.run_bind]
  cases h : (takeBack 32).run c with
  | none => rfl
  | some y =>
    change ((readPairs rs).run y.2).bind (fun z =>
      some ((orderPair r.number r.value y.1) :: z.1,z.2)) =
      prepend (orderPair r.number r.value y.1) ((readPairs rs).run y.2)
    cases (readPairs rs).run y.2 <;> rfl

def Exit (t : T) (c : Cursor) (rs : List Request) (acc : List Node)
    (out : Reply (List Node)) : Prop :=
  match out.1 with
  | .Err e => e = .ProofExhausted ∧ c.back.length < needed rs ∧
      (readPairs rs).run c = none ∧ Progress t c (32*(c.back.length/32)) out.2
  | .Ok table => needed rs ≤ c.back.length ∧ ∃ pairs,
      table = acc ++ pairs.flatMap entries ∧
      (readPairs rs).run c = some (pairs,afterBack c (needed rs)) ∧
      Progress t c (needed rs) out.2

theorem supplied (t : T) (c : Cursor) (r : Request) (rs : List Request)
    (acc : List Node) (b : Bytes) (h : r.peer = some b) (out : Reply (List Node))
    (tail : Exit t c rs (acc ++ entries (orderPair r.number r.value b)) out) :
    Exit t c (r::rs) acc out := by
  obtain ⟨status,u⟩ := out
  cases status with
  | Err e =>
    obtain ⟨err,short,stop,p⟩ := tail
    refine ⟨err,by simpa [needed,h] using short,?_,by exact p⟩
    rw [known_read _ _ _ _ h,stop]; rfl
  | Ok table =>
    obtain ⟨size,ps,eq,read,p⟩ := tail
    refine ⟨by simpa [needed,h] using size,orderPair r.number r.value b :: ps,?_,?_,?_⟩
    · simp [eq]
    · rw [known_read _ _ _ _ h,read]
      simp [prepend,needed,h]
    · simpa [needed,h] using p

theorem fetched (t u : T) (c : Cursor) (r : Request) (rs : List Request)
    (acc : List Node) (b : Bytes) (h : r.peer = none) (enough : 32 ≤ c.back.length)
    (taken : (takeBack 32).run c = some (b,afterBack c 32)) (first : Progress t c 32 u)
    (out : Reply (List Node))
    (tail : Exit u (afterBack c 32) rs (acc ++ entries (orderPair r.number r.value b)) out) :
    Exit t c (r::rs) acc out := by
  obtain ⟨status,z⟩ := out
  have size : (afterBack c 32).back.length = c.back.length - 32 := List.length_drop
  have need : needed (r::rs) = 32 + needed rs := by simp [needed,h]
  cases status with
  | Err e =>
    obtain ⟨err,short,stop,p⟩ := tail
    refine ⟨err,by omega,?_,?_⟩
    · rw [missing_read _ _ _ h,taken,Option.bind_some]
      simp [stop,prepend]
    · rw [show 32 * (c.back.length / 32) =
          32 + 32*((afterBack c 32).back.length / 32) by omega]
      exact first.comp p
  | Ok table =>
    obtain ⟨bound,ps,eq,read,p⟩ := tail
    refine ⟨by omega,orderPair r.number r.value b :: ps,?_,?_,?_⟩
    · simp [eq]
    · rw [missing_read _ _ _ h,taken,Option.bind_some]
      simp only [read,prepend,Option.map_some,need]
      simp [afterBack,List.drop_drop]
    · rw [need]
      exact first.comp p

end Compact.Portable.ReaderMerkle
