module

public import RosterTree
public import Blake3Agreement
import Mathlib.Tactic.IntervalCases

/-! Exact agreement between the extracted Rust compression and the
standalone BLAKE3 specification for arbitrary words and controls. -/

@[expose] public section
namespace Compact.Portable.Standard
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec

set_option maxHeartbeats 1500000

abbrev Block := Aeneas.Std.Array U32 16#usize
abbrev Key := Aeneas.Std.Array U32 8#usize

def words {n : Usize} (v : Aeneas.Std.Array U32 n) : Vector (BitVec 32) n.val :=
  Vector.ofFn fun i => v.val[i.val]'(by rw [v.property]; exact i.isLt) |>.bv

theorem get {n : Usize} (v : Aeneas.Std.Array U32 n) (i : Nat) (hi : i < n.val) :
    (words v)[i] = (v.val[i]'(by rw [v.property]; exact hi)).bv := by
  simp only [words, Vector.getElem_ofFn]

theorem put {n : Usize} (v : Aeneas.Std.Array U32 n) (i : Usize) (x : U32) (hi : i.val < n.val) :
    words (v.set i x) = (words v).set i.val x.bv := by
  apply Vector.ext
  intro j hj
  simp only [get, Array.set_val_eq, List.getElem_set, Vector.getElem_set]
  split <;> rfl

theorem getFin (v : Block) (i : Fin 16) :
    (show Blake3Chunk.Words from words v)[i] = (v.val[i.val]'(by simp [i.isLt])).bv := get v _ i.isLt

theorem mix (v : Block) (a b c d : Usize) (x y : U32)
    (ha : a.val < 16) (hb : b.val < 16) (hc : c.val < 16) (hd : d.val < 16) :
    RustRoster.mix v a b c d x y ⦃ z => words z =
      Blake3Chunk.g (words v) ⟨a.val,ha⟩ ⟨b.val,hb⟩ ⟨c.val,hc⟩ ⟨d.val,hd⟩ x.bv y.bv ⦄ := by
  unfold RustRoster.mix
  apply spec_bind (Array.index_usize_spec _ _ (by simpa using ha))
  rintro _ rfl
  apply spec_bind (Array.index_usize_spec _ _ (by simpa using hb))
  rintro _ rfl
  simp only [lift, bind_ok]
  apply spec_bind (Array.index_usize_spec _ _ (by simpa using hd))
  rintro _ rfl
  apply spec_bind (Array.index_usize_spec _ _ (by simpa using hc))
  rintro _ rfl
  apply spec_bind (Array.update_spec _ _ _ (by simpa using ha))
  rintro _ rfl
  apply spec_bind (Array.update_spec _ _ _ (by simpa using hb))
  rintro _ rfl
  apply spec_bind (Array.update_spec _ _ _ (by simpa using hc))
  rintro _ rfl
  apply spec_mono (Array.update_spec _ _ _ (by simpa using hd))
  rintro _ rfl
  rw [put _ _ _ hd, put _ _ _ hc, put _ _ _ hb, put _ _ _ ha]
  simp only [Blake3Chunk.g, getFin]
  rfl

theorem index {α : Type} {n : Usize} (v : Aeneas.Std.Array α n) (i : Usize) (h : i.val < n.val) :
    v.index_usize i = ok (v.val[i.val]'(by rw [v.property]; exact h)) := by
  simp [Array.index_usize, h]

theorem getBlock (v : Block) (j : Nat) (h : j < 16) :
    (show Blake3Chunk.Words from words v)[j] = (v.val[j]'(by simpa)).bv :=
  get v _ h

theorem round (v m : Block) :
    RustRoster.round v m ⦃ z => words z = Blake3Chunk.round (words v) (words m) ⦄ := by
  unfold RustRoster.round
  simp (disch := decide) only [index, bind_ok]
  apply spec_bind (mix _ _ _ _ _ _ _ (by decide) (by decide) (by decide) (by decide))
  intro v1 eq1
  apply spec_bind (mix _ _ _ _ _ _ _ (by decide) (by decide) (by decide) (by decide))
  intro v2 eq2
  apply spec_bind (mix _ _ _ _ _ _ _ (by decide) (by decide) (by decide) (by decide))
  intro v3 eq3
  apply spec_bind (mix _ _ _ _ _ _ _ (by decide) (by decide) (by decide) (by decide))
  intro v4 eq4
  apply spec_bind (mix _ _ _ _ _ _ _ (by decide) (by decide) (by decide) (by decide))
  intro v5 eq5
  apply spec_bind (mix _ _ _ _ _ _ _ (by decide) (by decide) (by decide) (by decide))
  intro v6 eq6
  apply spec_bind (mix _ _ _ _ _ _ _ (by decide) (by decide) (by decide) (by decide))
  intro v7 eq7
  apply spec_mono (mix _ _ _ _ _ _ _ (by decide) (by decide) (by decide) (by decide))
  intro v8 eq8
  simp only [eq8, eq7, eq6, eq5, eq4, eq3, eq2, eq1, Blake3Chunk.round, getBlock]
  rfl

theorem permute (m : Block) :
    RustRoster.permute m ⦃ out => words out = Blake3Chunk.permute (words m) ⦄ := by
  unfold RustRoster.permute
  simp (disch := decide) only [index,bind_ok,spec_ok]
  apply Vector.ext
  intro i hi
  change i < 16 at hi
  simp only [get, Array.make_val, Blake3Chunk.permute, getBlock]
  interval_cases i <;> rfl

theorem rounds (m v : Block) (n : Usize) :
    RustRoster.output_loop m v n ⦃ z => words z =
      Blake3Chunk.rounds n.val (words v) (words m) ⦄ := by
  rw [RustRoster.output_loop]
  split
  · have h : 0 < n.val := by scalar_tac
    apply spec_bind (round v m)
    intro v' hv
    apply spec_bind (permute m)
    intro m' hm
    step as ⟨n', hsub⟩
    apply spec_mono (rounds m' v' n')
    intro z eq
    rw [eq, hv, hm, show n.val = n'.val+1 by omega, Blake3Chunk.rounds]
  · have h : n.val = 0 := by scalar_tac
    rw [spec_ok, h]
    rfl
termination_by n.val
decreasing_by scalar_decr_tac

theorem getKey (v : Key) (j : Nat) (h : j < 8) :
    (show Blake3Chunk.CV from words v)[j] = (v.val[j]'(by simpa)).bv :=
  get v _ h

def full (cv : Blake3Chunk.CV) (m : Blake3Chunk.Words) (lo hi len flags : BitVec 32) :
    Blake3Chunk.CV × Blake3Chunk.CV :=
  let v := Blake3Chunk.rounds 7 (Blake3Chunk.initial cv lo hi len flags) m
  (Vector.ofFn fun i => v[i.val] ^^^ v[i.val + 8],
   Vector.ofFn fun i => v[i.val + 8] ^^^ cv[i.val])

def pair (z : Key × Key) := (words z.1, words z.2)

theorem output (cv : Key) (m : Block) (lo hi len flags : U32) :
    RustRoster.output cv m lo hi len flags ⦃ z =>
      pair z = full (words cv) (words m) lo.bv hi.bv len.bv flags.bv ⦄ := by
  unfold RustRoster.output
  simp (disch := decide) only [index, lift, bind_ok]
  apply spec_bind (rounds m _ _)
  intro v eq
  have init : words v = Blake3Chunk.rounds 7
      (Blake3Chunk.initial (words cv) lo.bv hi.bv len.bv flags.bv) (words m) := by
    rw [eq]
    apply congrArg (fun iv => Blake3Chunk.rounds 7 iv (words m))
    apply Vector.ext
    intro j hj
    change j < 16 at hj
    simp only [get, Array.make_val, Blake3Chunk.initial, getKey]
    interval_cases j <;> rfl
  rw [spec_ok, full]
  simp only [pair, ← init, Prod.mk.injEq]
  constructor <;> apply Vector.ext <;> intro j hj <;> change j < 8 at hj
  all_goals
    simp only [get, Array.make_val, Vector.getElem_ofFn, getBlock, getKey]
    interval_cases j <;> rfl

theorem compress (cv : Key) (m : Block) (lo hi len flags : U32) :
    RustRoster.compress cv m lo hi len flags ⦃ z =>
      words z = Blake3Chunk.compress (words cv) (words m) lo.bv hi.bv len.bv flags.bv ⦄ := by
  unfold RustRoster.compress
  apply spec_bind (output cv m lo hi len flags)
  rintro ⟨x,y⟩ h
  change ok x ⦃ z => words z =
    Blake3Chunk.compress (words cv) (words m) lo.bv hi.bv len.bv flags.bv ⦄
  rw [spec_ok]
  exact congrArg Prod.fst h

end Compact.Portable.Standard
