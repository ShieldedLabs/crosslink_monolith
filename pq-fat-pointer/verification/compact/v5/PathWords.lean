module
public import RustPaths
public import ReaderDecode
public import TapeDigest

/-! The signer mapper decodes 48 key bytes and 80 hint bytes. The word
conversion below follows the actual Rust copy and from_le_bytes call. -/
@[expose] public section
namespace Compact.Portable.PathWords
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatProtocol

set_option maxHeartbeats 1200000

theorem word (p : Slice U8) (o : Usize) (h : o.val + 8 ≤ p.val.length) :
    RustPaths.word p o ⦃ w => w.val = low 8 ((bytes p).drop o.val) ⦄ := by
  unfold RustPaths.word
  step as ⟨_,rest,_,_,_,hr⟩
  step as ⟨front,_,_,_,hf,_⟩
  step as ⟨s,back,hs,hb⟩
  step as ⟨r,hcopy⟩
  rw [ReaderDecode.le64]
  simp [low, bytes, hb, hcopy, hf, hr, List.map_take, List.map_drop,
    Nat.min_eq_left (show 8 ≤ p.val.length - o.val by omega)]

def limbs {n : Usize} (a : Aeneas.Std.Array U64 n) : List Nat :=
  a.val.map fun x => x.val

def keyWords (bs : Bytes) : List Nat :=
  [low 8 bs, low 8 (bs.drop 8), low 8 (bs.drop 16), low 8 (bs.drop 24),
    low 8 (bs.drop 32), low 8 (bs.drop 40)]

def digestWords (bs : Bytes) : List Nat :=
  [low 8 bs, low 8 (bs.drop 8), low 8 (bs.drop 16), low 8 (bs.drop 24)]

def messageWords (bs : Bytes) : List (List Nat) :=
  [[low 8 (bs.drop 32), low 8 (bs.drop 40)],
   [low 8 (bs.drop 48), low 8 (bs.drop 56)],
   [low 8 (bs.drop 64), low 8 (bs.drop 72)]]

theorem key (p : Slice U8) (h : 48 ≤ p.val.length) :
    RustPaths.key p ⦃ a => limbs a = keyWords (bytes p) ⦄ := by
  unfold RustPaths.key
  apply spec_bind (word _ _ (by scalar_tac))
  intro a ha
  apply spec_bind (word _ _ (by scalar_tac))
  intro b hb
  apply spec_bind (word _ _ (by scalar_tac))
  intro c hc
  apply spec_bind (word _ _ (by scalar_tac))
  intro d hd
  apply spec_bind (word _ _ (by scalar_tac))
  intro e he
  apply spec_bind (word _ _ (by scalar_tac))
  intro f hf
  simp [spec_ok, keyWords, limbs, ha, hb, hc, hd, he, hf]

theorem digest (p : Slice U8) (h : 32 ≤ p.val.length) :
    RustPaths.digest p ⦃ a => limbs a = digestWords (bytes p) ⦄ := by
  unfold RustPaths.digest
  apply spec_bind (word _ _ (by scalar_tac))
  intro a ha
  apply spec_bind (word _ _ (by scalar_tac))
  intro b hb
  apply spec_bind (word _ _ (by scalar_tac))
  intro c hc
  apply spec_bind (word _ _ (by scalar_tac))
  intro d hd
  simp [spec_ok, digestWords, limbs, ha, hb, hc, hd]

theorem messages (p : Slice U8) (h : 80 ≤ p.val.length) :
    RustPaths.messages p ⦃ a => a.val.map limbs = messageWords (bytes p) ⦄ := by
  unfold RustPaths.messages
  apply spec_bind (word _ _ (by scalar_tac))
  intro a ha
  apply spec_bind (word _ _ (by scalar_tac))
  intro b hb
  apply spec_bind (word _ _ (by scalar_tac))
  intro c hc
  apply spec_bind (word _ _ (by scalar_tac))
  intro d hd
  apply spec_bind (word _ _ (by scalar_tac))
  intro e he
  apply spec_bind (word _ _ (by scalar_tac))
  intro f hf
  simp [spec_ok, messageWords, limbs, ha, hb, hc, hd, he, hf]

theorem key_prefix (xs : Bytes) :
    keyWords (xs.take 48) = keyWords xs := by
  simp [keyWords, low, List.drop_take, List.take_take]

theorem digest_prefix (xs : Bytes) :
    digestWords (xs.take 80) = digestWords xs := by
  simp [digestWords, low, List.drop_take, List.take_take]

theorem messages_prefix (xs : Bytes) :
    messageWords (xs.take 80) = messageWords xs := by
  simp [messageWords, low, List.drop_take, List.take_take]

end Compact.Portable.PathWords
