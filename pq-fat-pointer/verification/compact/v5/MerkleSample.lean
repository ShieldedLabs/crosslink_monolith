module
import all Init.Control.State
import all Init.Control.Option
public import PositionRoute
public import MerkleStored

/-! Every checked opening receives a nonempty list of in-range positions
    by construction, including when the last draw contributes just one. -/
@[expose] public section
namespace Compact.Portable.MerkleFrontier
open FlatSpec FlatProtocol PhysicalTape

set_option maxHeartbeats 1400000

private theorem bounded_continue {A : Type} (d cap : Nat) (pos : 0 < d) (width : d ≤ 64)
    (is out : List Nat) (partialSize : out.length ≤ cap)
    (capacity : cap ≤ out.length + is.length * (192/d))
    (inside : ∀ q ∈ out, q < 2^d)
    (f g : List Nat → Program A)
    (same : ∀ qs, qs.length = cap → (∀ q ∈ qs, q < 2^d) → f qs = g qs) :
    (PositionBits.bounded sample (PositionRoute.read d) d cap is out >>= f) =
      (PositionBits.bounded sample (PositionRoute.read d) d cap is out >>= g) := by
  induction is generalizing out with
  | nil =>
    simp only [List.length_nil,Nat.zero_mul,Nat.add_zero] at capacity
    simpa [PositionBits.bounded] using same out (by omega) inside
  | cons i is ih =>
    rw [PositionBits.bounded]
    simp only [bind_assoc]
    apply congrArg (Bind.bind sample)
    funext x
    rw [PositionRoute.read_eq d pos width x _ (Nat.min_le_left ..)]
    simp only [pure_bind]
    apply ih
    · simp only [List.length_append,PositionBits.indices,List.length_map,List.length_range']
      omega
    · simp only [List.length_cons,Nat.succ_mul] at capacity
      simp only [List.length_append,PositionBits.indices,List.length_map,List.length_range']
      omega
    · intro q h
      rcases List.mem_append.mp h with old|fresh
      · exact inside _ old
      obtain ⟨j,_,rfl⟩ := List.mem_map.mp fresh
      exact Nat.mod_lt _ (Nat.pow_pos (by decide))

/-- A successful sampler never reaches a row callback outside this domain.
    No condition is placed on the successful challenge values. -/
theorem sampled {A : Type} (v : FlatProtocol.Level)
    (depth : 0 < v.depth ∧ v.depth ≤ 64) (count : 0 < v.count)
    (f g : List Nat → Program A)
    (same : ∀ qs, qs.length = v.count → qs ≠ [] → (∀ q ∈ qs, q < 2^v.depth) → f qs = g qs) :
    (PositionRoute.query v >>= f) = (PositionRoute.query v >>= g) := by
  simp only [PositionRoute.query,PositionRoute.positions,bind_assoc]
  apply congrArg (Bind.bind PhysicalChecks.nonce)
  funext _
  apply congrArg (Bind.bind _)
  funext _
  apply bounded_continue _ _ depth.1 depth.2
  · exact Nat.zero_le _
  · rw [List.length_range',List.length_nil,Nat.zero_add]
    exact (PositionBits.draw_count _ _ (Nat.div_pos (by omega) depth.1)).1
  · simp
  · intro qs len inside
    apply same qs len _ inside
    intro no
    simp [no] at len
    omega

/-- Delay includes the additional draw on nonterminal levels. The two
    computations agree through nonce, sampling, delay, Merkle and event. -/
theorem sampled_open (v : FlatProtocol.Level) (root : Bytes) (wide : Bool) (width : Nat)
    (delay : Program Unit)
    (depth : 0 < v.depth ∧ v.depth ≤ 64) (count : 0 < v.count)
    (padding : width = if wide then 64 else v.words) (fits : v.words ≤ width) :
    (do let qs ← PositionRoute.query v
        delay
        logged v root width qs) = (do
      let qs ← PositionRoute.query v
      delay
      PhysicalChecks.openRows v root wide qs) := by
  apply sampled v depth count
  intro qs _ nonempty inside
  rw [logged_eq v root wide _ qs padding fits,opening_eq v root wide qs nonempty inside]

end Compact.Portable.MerkleFrontier
