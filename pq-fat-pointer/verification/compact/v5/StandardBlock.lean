module

public import StandardMix

/-! Zero padding, little-endian words and digest serialization. All
arithmetic and all memory operations are checked in the extracted program. -/

@[expose] public section
namespace Compact.Portable.Standard
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec

set_option maxHeartbeats 1800000

theorem padded (data : Slice U8) (i : Usize) :
    RustRoster.padded data i ⦃ z => z.val = Pilot.byte (bytes data) i.val ∧ z.val < 256 ⦄ := by
  unfold RustRoster.padded
  dsimp only
  split
  · have bound : i.val < data.val.length := by scalar_tac
    step as ⟨x, hx⟩
    simp only [byte_eq data _ bound, hx]
    scalar_tac
  · have bound : (bytes data).length ≤ i.val := by rw [bytes_length]; scalar_tac
    simp [spec_ok, Pilot.byte, List.getElem?_eq_none bound]

private def Filled (data : Slice U8) (m : Block) (endAt : Nat) : Prop :=
  ∀ j : Nat, j < endAt → ∀ h : j < 16,
     (words m)[j] = (Blake3Chunk.load 16 (bytes data))[j]

private theorem load_loop (data : Slice U8) (m : Block) (i : Usize)
    (complete : Filled data m i.val) :
    RustRoster.load_loop data m i ⦃ out => words out = Blake3Chunk.load 16 (bytes data) ⦄ := by
  rw [RustRoster.load_loop]
  split
  · have hi : i.val < 16 := by scalar_tac
    step as ⟨j, hj⟩
    apply spec_bind (padded data j)
    rintro a ⟨ha, a8⟩
    step as ⟨j1, hj1⟩
    apply spec_bind (padded data j1)
    rintro b ⟨hb, b8⟩
    step as ⟨b', hb'⟩
    step as ⟨ab, hab⟩
    step as ⟨j2,hj2⟩
    apply spec_bind (padded data j2)
    rintro c ⟨hc,c8⟩
    step as ⟨c',hc'⟩
    step as ⟨abc, habc⟩
    step as ⟨j3,hj3⟩
    apply spec_bind (padded data j3)
    rintro d ⟨hd,d8⟩
    step as ⟨d',hd'⟩
    step as ⟨abcd, habcd⟩
    apply spec_bind (UScalar.cast_inBounds_spec _ _ (by scalar_tac))
    intro x hx
    apply spec_bind (Array.update_spec _ _ _ (by simpa using hi))
    rintro _ rfl
    step as ⟨next, hn⟩
    apply load_loop data _ next
    intro k hk bound
    rw [put _ _ _ hi, Vector.getElem_set]
    split
    · rename_i same
      subst k
      simp only [Blake3Chunk.load, Vector.getElem_ofFn]
      have pack : x.val = Pilot.byte (bytes data) (4 * i.val) +
          256 * Pilot.byte (bytes data) (4 * i.val + 1) +
          65536 * Pilot.byte (bytes data) (4 * i.val + 2) +
          16777216 * Pilot.byte (bytes data) (4 * i.val + 3) := by
        rw [hx, habcd, habc, hab, hb', hc', hd', ha, hb, hc, hd, hj3, hj2, hj1, hj, Nat.mul_comm i.val]
      simp only [List.getD_eq_getElem?_getD, Nat.add_zero]
      unfold Pilot.byte at pack
      rw [← pack]
      change x.bv = BitVec.ofNat 32 x.bv.toNat
      simp
    · exact complete k (by omega) bound
  · have large : 16 ≤ i.val := by scalar_tac
    rw [spec_ok]
    apply Vector.ext
    intro j hj
    change j < 16 at hj
    exact complete j (by omega) hj
termination_by 16 - i.val
decreasing_by scalar_decr_tac

theorem load (data : Slice U8) :
    RustRoster.load data ⦃ m => words m = Blake3Chunk.load 16 (bytes data) ⦄ :=
  load_loop data _ 0#usize (by intro j h; exact False.elim (Nat.not_lt_zero j h))

private def Written (cv : Key) (out : Root) (endAt : Nat) : Prop :=
  ∀ j : Nat, j < endAt → ∀ h : j < 32,
    (out.val[j]'(by simpa)).val =
       ((cv.val[j/4]'(by simp; omega)).val >>> (8*(j%4))) % 256

private theorem write_loop (cv : Key) (out : Root) (i : Usize) (done : Written cv out i.val) :
    RustRoster.write_loop cv out i ⦃ z => rootBytes z = Blake3Chunk.write (words cv) ⦄ := by
  rw [RustRoster.write_loop]
  split
  · have bound : i.val < 32 := by scalar_tac
    step as ⟨j,hj⟩
    step as ⟨word,hword⟩
    step as ⟨k,hk⟩
    step as ⟨count,hcount⟩
    step as ⟨shifted,eq⟩
    simp only [lift,bind_ok]
    apply spec_bind (Array.update_spec _ _ _ (by simpa using bound))
    rintro _ rfl
    step as ⟨next, hn⟩
    apply write_loop cv _ next
    intro t ht h
    simp only [Array.set_val_eq, List.getElem_set]
    split
    · rename_i same
      subst t
      rw [UScalar.cast_val_eq]
      simp only [eq, hcount, hk, hword, hj]
      rfl
    · exact done t (by omega) h
  · have large : 32 ≤ i.val := by scalar_tac
    rw [spec_ok]
    apply List.ext_getElem (by simp [Blake3Chunk.write])
    intro j h _
    have j32 : j < 32 := by simpa using h
    apply UInt8.toNat_inj.mp
    simp only [rootBytes, List.getElem_map, Blake3Chunk.write, List.getElem_ofFn,
      getKey, UInt8.toNat_ofNat', UInt8.toNat_ofBitVec, UScalar.bv_toNat]
    rw [done j (by omega) j32, Nat.shiftRight_eq_div_pow, pow_mul]
    rfl
termination_by 32 - i.val
decreasing_by scalar_decr_tac

theorem write (cv : Key) :
    RustRoster.write cv ⦃ out => rootBytes out = Blake3Chunk.write (words cv) ⦄ :=
  write_loop cv _ 0#usize (by intro j h; exact False.elim (Nat.not_lt_zero j h))

theorem single (cv : Key) (mode : U32) (data : Slice U8) (size : data.val.length ≤ 64) :
    RustRoster.single cv mode data ⦃ z =>
      words z = Blake3Chunk.stream (words cv) mode.bv true (bytes data) 0 ⦄ := by
  unfold RustRoster.single
  apply spec_bind (load data)
  intro m hm
  apply spec_bind (UScalar.cast_inBounds_spec _ _ (by scalar_tac))
  intro n hn
  simp only [lift, bind_ok]
  apply spec_mono (compress _ _ _ _ _ _)
  intro result eq
  rw [eq, hm, Blake3Chunk.stream]
  simp only [Blake3Chunk.block, bytes_length, size, ite_true]
  have len : n.bv = BitVec.ofNat 32 data.val.length := by
    have e : n.val = data.val.length := by scalar_tac
    rw [← e]
    change n.bv = BitVec.ofNat 32 n.bv.toNat
    simp
  rw [← len]
  rfl

theorem derive (context material : Slice U8)
    (c : context.val.length ≤ 64) (m : material.val.length ≤ 64) :
    RustRoster.derive context material ⦃ out =>
      rootBytes out = ApplicationHash.derive (bytes context) (bytes material) ⦄ := by
  have expected := Blake3Agreement.derive (bytes context) (bytes material)
  have cs : (bytes context).length ≤ 1024 := by rw [bytes_length]; omega
  have ms : (bytes material).length ≤ 1024 := by rw [bytes_length]; omega
  simp only [Blake3Chunk.derive, cs, ms, and_self, ite_true, Option.some.injEq] at expected
  unfold RustRoster.derive
  apply spec_bind (single _ _ _ c)
  intro key hkey
  apply spec_bind (single _ _ _ m)
  intro value hv
  apply spec_mono (write value)
  intro out eq
  rw [eq, hv, hkey, ← expected]
  rfl

end Compact.Portable.Standard
