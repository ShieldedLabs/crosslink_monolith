module
public import FullPair

/-!
The full parent recipient has access to two ordered statements and one
packet. This module checks the supported profile, the exact body supplied
to the backend, and the two independent caller policies. The complete
native body verifier has a separate correspondence obligation.
-/

@[expose] public section
namespace Compact.Parent
open FlatSpec FlatContract FlatProtocol
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot Portable
open Portable.CallerCheck

set_option maxHeartbeats 1500000

/-- "CLBFULL6", flat version, hash suite, log inverse rate and arity. -/
def profile : Bytes := [67,76,66,70,85,76,76,54,5,1,1,2]

def payload (expected packet : Bytes) : Option Bytes :=
  if expected = profile ∧ 12 < packet.length ∧ packet.length ≤ cap ∧
      packet.take 12 = expected then some (packet.drop 12) else none

theorem profile_length : profile.length = 12 := rfl

theorem payload_iff (expected packet body : Bytes) :
    payload expected packet = some body ↔
      expected = profile ∧ packet = profile ++ body ∧ body ≠ [] ∧
      12 + body.length ≤ cap := by
  constructor
  · intro h
    unfold payload at h
    split at h
    · rename_i hq
      obtain ⟨rfl, large, small, same⟩ := hq
      have eq := List.take_append_drop 12 packet
      rw [same, Option.some.inj h] at eq
      have size := congrArg List.length eq
      rw [List.length_append, profile_length] at size
      exact ⟨rfl, eq.symm, List.ne_nil_of_length_pos (by omega), by omega⟩
    · contradiction
  · rintro ⟨rfl, rfl, ne, small⟩
    have pos := List.length_pos_of_ne_nil ne
    have big : 12 < 12 + body.length := by omega
    have take : (profile ++ body).take 12 = profile := by
      rw [← profile_length, List.take_left]
    have drop : (profile ++ body).drop 12 = body := by
      rw [← profile_length, List.drop_left]
    simp [payload, profile_length, take, drop, small, big]

/-- The backend always receives the complete suffix. Any invalid statement,
    arithmetic failure or unconsumed transcript must be rejected there. -/
abbrev BodyVerifier := Pair.Public → Bytes → Bool

def check (body : BodyVerifier) (expected : Bytes) (s : Pair.Public) (p : Bytes) : Bool :=
  if s.first.length = 238 ∧ s.second.length = 238 then
    match payload expected p with
    | some data => body s data
    | none => false
  else false

def Accepts (body : BodyVerifier) (expected : Bytes) (s : Pair.Public) (p : Bytes) : Prop :=
  s.first.length = 238 ∧ s.second.length = 238 ∧ expected = profile ∧
  ∃ data, p = profile ++ data ∧ data ≠ [] ∧ 12 + data.length ≤ cap ∧ body s data = true

theorem check_iff (body : BodyVerifier) (expected : Bytes) (s : Pair.Public) (p : Bytes) :
    check body expected s p = true ↔ Accepts body expected s p := by
  have splitData : (∃ d, payload expected p = some d ∧ body s d = true) ↔
      expected = profile ∧ ∃ data, p = profile ++ data ∧ data ≠ [] ∧
        12 + data.length ≤ cap ∧ body s data = true := by
    simp only [payload_iff]
    exact ⟨fun ⟨d, ⟨h, a, b, c⟩, ok⟩ => ⟨h, d, a, b, c, ok⟩,
      fun ⟨h, d, a, b, c, ok⟩ => ⟨d, ⟨h, a, b, c⟩, ok⟩⟩
  unfold Accepts
  rw [← splitData]
  unfold check
  split
  · rename_i ok
    cases e : payload expected p <;> simp [ok.1, ok.2]
  · rename_i bad
    simp [← and_assoc, bad]

/-- The marker emitted by the extracted constant has exactly the specified bytes. -/
theorem marker_exact : bytes (Aeneas.Std.Array.to_slice RustRoster.FULL_PROFILE) = profile := by
  unfold RustRoster.FULL_PROFILE
  rfl

theorem marker_bound : RustRoster.FULL_LIMIT.val = cap := by
  unfold RustRoster.FULL_LIMIT
  rfl

theorem translated_payload (a p : Slice U8) :
    RustRoster.parent_payload a p ⦃ out => out.map bytes = payload (bytes a) (bytes p) ⦄ := by
  unfold RustRoster.parent_payload
  dsimp only
  split
  · have short : a.val.length ≠ 12 := by scalar_tac
    have wrong : bytes a ≠ profile := fun eq => short (by simpa [profile_length] using congrArg List.length eq)
    simp [spec_ok, payload, wrong]
  have ha : a.val.length = 12 := by scalar_tac
  have size : (bytes a).length = 12 := by simp [ha]
  split
  · have small : p.val.length ≤ 12 := by scalar_tac
    simp [spec_ok, payload, Nat.not_lt.mpr small]
  have big : 12 < p.val.length := by scalar_tac
  split
  · have large : p.val.length > cap := by rw [← marker_bound]; scalar_tac
    simp [spec_ok, payload, Nat.not_le.mpr large]
  have fit : p.val.length ≤ cap := by rw [← marker_bound]; scalar_tac
  let marker := Aeneas.Std.Array.to_slice RustRoster.FULL_PROFILE
  have hm : marker.val.length = 12 := by
    rw [← bytes_length, marker_exact, profile_length]
  unfold RustRoster.match_range
  simp only [lift, bind_ok]
  apply spec_bind (matchRange a marker 0#usize 12#usize (by simp [ha]) (by simp [hm]))
  intro b same
  have markerMatch : b = true ↔ bytes a = profile := by
    simpa [Same, marker, marker_exact, List.take_of_length_le (le_of_eq size),
      List.take_of_length_le (le_of_eq profile_length)] using same
  split
  · rename_i hit
    apply spec_bind (matchRange a p 0#usize 12#usize (by simp [ha]) (by simp; omega))
    intro c head
    have headMatch : c = true ↔ (bytes p).take 12 = bytes a := by
      rw [show ((bytes p).take 12 = bytes a) ↔ (bytes a = (bytes p).take 12) from eq_comm]
      simpa [Same, List.take_of_length_le (le_of_eq size)] using head
    split
    · rename_i yes
      step as ⟨header, data, _, _, _, suffix⟩
      rw [payload, ite_eq_left ⟨markerMatch.mp hit, by simpa using big, by simpa using fit, headMatch.mp yes⟩]
      simp [bytes, suffix]
    · rename_i no
      simp [spec_ok, payload, mt headMatch.mpr no]
  · rename_i miss
    simp [spec_ok, payload, mt markerMatch.mpr miss]

variable {K : Type} {kernel : RustRoster.ParentKernel K} {body : BodyVerifier}

/-- The contract for the cryptographic part of the recipient. The caller
    supplies exactly two 238-byte statements and a bounded, nonempty suffix. -/
def Law (kernel : RustRoster.ParentKernel K) (body : BodyVerifier) : Prop :=
  ∀ (a b d : Slice U8), a.val.length = 238 → b.val.length = 238 →
    0 < d.val.length → 12 + d.val.length ≤ cap →
    kernel.verify a b d ⦃ yes => yes = body ⟨bytes a, bytes b⟩ (bytes d) ⦄

theorem translated (law : Law kernel body) (profile a b p : Slice U8) :
    RustRoster.verify_parent kernel profile a b p ⦃ yes =>
      yes = true ↔ Accepts body (bytes profile) ⟨bytes a, bytes b⟩ (bytes p) ⦄ := by
  unfold RustRoster.verify_parent
  dsimp only
  split
  · have bad : a.val.length ≠ 238 := by scalar_tac
    simp [spec_ok, Accepts, bad]
  have ha : a.val.length = 238 := by scalar_tac
  split
  · have bad : b.val.length ≠ 238 := by scalar_tac
    simp [spec_ok, Accepts, bad]
  have hb : b.val.length = 238 := by scalar_tac
  apply spec_bind (translated_payload profile p)
  intro out read
  rw [← check_iff]
  cases out with
  | none => simp [spec_ok, check, ← read, ha, hb]
  | some data =>
    obtain ⟨_, _, ne, fit⟩ := (payload_iff _ _ _).mp read.symm
    have pos : 0 < data.val.length := by simpa using List.length_pos_of_ne_nil ne
    apply spec_mono (law a b data ha hb pos (by simpa using fit))
    intro yes same
    simp [check, ← read, ha, hb, same]

theorem translated_for (law : Law kernel body) (profile x y a b p : Slice U8) (l r : Bool) :
    RustRoster.verify_parent_for kernel profile x l y r a b p ⦃ yes =>
      yes = true ↔ Pinned (bytes x) l (bytes a) ∧ Pinned (bytes y) r (bytes b) ∧
         Accepts body (bytes profile) ⟨bytes a, bytes b⟩ (bytes p) ⦄ := by
  unfold RustRoster.verify_parent_for
  apply spec_bind (CallerCheck.compare x a l)
  intro left eq
  split
  · rename_i ok
    apply spec_bind (CallerCheck.compare y b r)
    intro right other
    split
    · rename_i yes
      apply spec_mono (translated law profile a b p)
      intro out res
      simp [eq.mp ok, other.mp yes, res]
    · rename_i no
      simp [spec_ok, mt other.mpr no]
  · rename_i bad
    simp [spec_ok, mt eq.mpr bad]

/-- Instantiating the translated driver with any pure Lean function isolates
    the envelope proof from the as-yet unverified native body verifier. -/
def withBody (body : BodyVerifier) : RustRoster.ParentKernel Unit where
  verify a b d := ok (body ⟨bytes a, bytes b⟩ (bytes d))

theorem withBody_law (body : BodyVerifier) : Law (withBody body) body := by
  intro a b d _ _ _ _
  simp [withBody, spec_ok]

theorem mixed (body : BodyVerifier) (profile a b p : Slice U8) :
    RustRoster.verify_parent (withBody body) profile a b p ⦃ yes =>
      yes = true ↔ Accepts body (bytes profile) ⟨bytes a, bytes b⟩ (bytes p) ⦄ :=
  translated (withBody_law body) profile a b p

/-- Transfer caller policy to both *standalone* decisions under the two-child
    relation. No child bytes have to be recoverable from the public packet. -/
theorem pinned_children {s : Pair.Public} {x y : Bytes} {l r : Bool}
    (ha : Pinned x l s.first) (hb : Pinned y r s.second) :
    Pair.Claim cfg s ↔
      ∃ p : Pair.Children, Intended x l cfg ⟨s.first, p.first⟩ ∧
        Intended y r cfg ⟨s.second, p.second⟩ := by
  simp only [Pair.Claim, Pair.Relation, Pair.Child, intended_iff, ha, hb, true_and]

/-- The two accepted public inputs always have a fixed, separate length. -/
theorem lengths {body : BodyVerifier} {expected p : Bytes} {s : Pair.Public}
    (ok : Accepts body expected s p) :
    expected = profile ∧ (s.first ++ s.second).length = 476 ∧ 12 < p.length ∧ p.length ≤ cap := by
  obtain ⟨ha, hb, rfl, d, rfl, ne, small, _⟩ := ok
  have big := List.length_pos_of_ne_nil ne
  rw [List.length_append, ha, hb, List.length_append, profile_length]
  exact ⟨rfl, rfl, by omega, small⟩

end Compact.Parent
