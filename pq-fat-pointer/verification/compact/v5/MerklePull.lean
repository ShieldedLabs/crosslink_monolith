module
import all Init.Control.State
import all Init.Control.Option
import all MerkleWindow
public import MerkleParents

/-! Direct storage-facing bridge over the complete unread suffix. This
    local state operation is definitionally ReadStore.back 32. -/
@[expose] public section
namespace Compact.Portable.ReaderMerkle
open Aeneas Aeneas.Std Result WP RustPilot
open FlatSpec RustNonce ReaderNonce ReaderTranscript MerkleFrontier
set_option maxHeartbeats 1000000

abbrev Pull := StateT Bytes Option

def back : Pull Bytes := fun tail => TapeCursor.cutBack tail 32

def pull (rs : List Request) : Pull (List Branch) := rs.mapM (fill back)

private theorem supplied_pull (p : Bytes) (r : Request) (rs : List Request) (b : Bytes)
    (known : r.peer = some b) :
    (pull (r :: rs)).run p = ((pull rs).run p).map
      (fun q => (orderPair r.number r.value b :: q.1,q.2)) := by
  simp only [pull,List.mapM_cons,fill,known,pure_bind,StateT.run_bind]
  cases h : (pull rs).run p <;> simp [pull] at h <;> rw [h] <;> rfl

private theorem absent_pull (p : Bytes) (r : Request) (rs : List Request)
    (missing : r.peer = none) :
    (pull (r :: rs)).run p = (TapeCursor.cutBack p 32).bind (fun y =>
      ((pull rs).run y.2).map (fun q => (orderPair r.number r.value y.1 :: q.1,q.2))) := by
  simp only [pull,List.mapM_cons,fill,missing,LawfulMonad.bind_assoc,pure_bind]
  simp only [StateT.run_bind]
  have run : back.run p = TapeCursor.cutBack p 32 := rfl
  rw [run]
  cases (TapeCursor.cutBack p 32) with
  | none => rfl
  | some y =>
    change ((pull rs).run y.2).bind (fun z =>
      some ((orderPair r.number r.value y.1) :: z.1,z.2)) =
      ((pull rs).run y.2).map (fun q => (orderPair r.number r.value y.1 :: q.1,q.2))
    cases (pull rs).run y.2 <;> rfl

structure Kept (t u : T) : Prop where
  limit : Bounded u
  accounted : u.path_bytes.val + (bytes u.proof).length =
    t.path_bytes.val + (bytes t.proof).length
  sponge : u.sponge = t.sponge
  log : u.read = t.read
  mode : u.checked = t.checked

theorem Kept.refl (t : T) (bound : Bounded t) : Kept t t := ⟨bound,rfl,rfl,rfl,rfl⟩

theorem Kept.trans {t u z : T} (first : Kept t u) (second : Kept u z) : Kept t z :=
  ⟨second.limit,second.accounted.trans first.accounted,second.sponge.trans first.sponge,
    second.log.trans first.log,second.mode.trans first.mode⟩

def Pulled (t : T) (acc : List Node) (result : Option (List Branch × Bytes))
    (out : Reply (List Node)) : Prop :=
  Kept t out.2 ∧
  match out.1 with
  | .Err e => e = .ProofExhausted ∧ result = none
  | .Ok table => ∃ ps, result = some (ps,bytes out.2.proof) ∧
      table = acc ++ ps.flatMap entries

private theorem extend {t u : T} {p : Branch} {acc : List Node}
    {result : Option (List Branch × Bytes)} {out : Reply (List Node)}
    (first : Kept t u) (h : Pulled u (acc ++ entries p) result out) :
    Pulled t acc (result.map fun q => (p::q.1,q.2)) out := by
  refine ⟨first.trans h.1,?_⟩
  have tail := h.2
  cases status : out.1 with
  | Err e =>
    rw [status] at tail
    exact ⟨tail.1,by rw [tail.2]; rfl⟩
  | Ok table =>
    rw [status] at tail
    obtain ⟨ps,read,eq⟩ := tail
    exact ⟨p::ps,by rw [read]; rfl,by simp [eq]⟩

theorem replay_pull (t : T) (bound : Bounded t) (rs : List Request) (acc : List Node) :
    replay rs t acc ⦃ out => Pulled t acc ((pull rs).run (bytes t.proof)) out ⦄ := by
  induction rs generalizing t acc with
  | nil =>
    rw [replay,spec_ok]
    exact ⟨Kept.refl t bound,[],by simp [pull],by simp⟩
  | cons r rs ih =>
    cases peer : r.peer with
    | some b =>
      rw [supplied_pull _ _ _ _ peer]
      simp only [replay,peer]
      exact spec_mono (ih t bound _) fun _ h => extend (Kept.refl _ bound) h
    | none =>
      obtain ⟨⟨status,u⟩,call,post⟩ := found (sibling_exact t bound)
      rw [absent_pull _ _ _ peer]
      simp only [replay,peer,call,bind_ok,uncurry_apply_pair]
      cases status with
      | Err e =>
        obtain ⟨err,untouched,short⟩ := post
        change u = t at untouched
        subst u
        rw [spec_ok]
        exact ⟨Kept.refl _ bound,err,by rw [TapeCursor.cutBack,ite_eq_right (Nat.not_le.mpr short)]; rfl⟩
      | Ok b =>
        obtain ⟨cut,count,limit,sponge,log,mode⟩ := post
        change TapeCursor.cutBack (bytes t.proof) 32 =
          some (bytes b.to_slice,bytes u.proof) at cut
        have first : Kept t u := by
          refine ⟨limit,?_,sponge,log,mode⟩
          unfold TapeCursor.cutBack at cut
          split at cut
          · obtain ⟨_,rest⟩ := Prod.mk.inj (Option.some.inj cut)
            rw [←rest,List.length_take,count]
            omega
          · contradiction
        rw [cut,Option.bind_some]
        exact spec_mono (ih u limit _) fun _ h => extend first h

/-- The exact back-only suffix projection used by the storage walk.
    No front/back split or represented sponge hypothesis is needed. -/
theorem level_pull (t : T) (bound : Bounded t) (src : Slice Entry)
    (room : 2*src.val.length ≤ Usize.max) :
    transcript.Transcript.merkle_level t src ⦃ out =>
      Pulled t [] ((pull (scan (nodes src.val))).run (bytes t.proof)) (output out) ⦄ := by
  have h := replay_pull t bound (scan (nodes src.val)) []
  rw [← level_scan t src room] at h
  exact erase_spec h

end Compact.Portable.ReaderMerkle
