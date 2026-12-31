module
public import RustYmm.Contents
@[expose] public section
namespace RustYmm
open Aeneas Aeneas.Std Result ScalarBridge
open _root_.core.core_arch.x86
open field.gf2_64x3 field.gf2_64x3.x86_64
set_option linter.internalConstructors false
noncomputable section

theorem table_step (t t' : Std.Array U8 32#usize) (i j r : Std.Usize)
    (h : i < 32#usize) (succ : i + 1#usize = ok j)
    (mod : i % 16#usize = ok r)
    (updated : Std.Array.update t i (output (r.bv.setWidth 8)) = ok t') :
    G_SPILL_256_loop t i = G_SPILL_256_loop t' j := by
  have r1 (a : U8) : a >>> 1#i32 = ok (⟨a.bv >>> 1⟩ : U8) := rfl
  have r3 (a : U8) : a >>> 3#i32 = ok (⟨a.bv >>> 3⟩ : U8) := rfl
  have l1 (a : U8) : a <<< 1#i32 = ok (⟨a.bv <<< 1⟩ : U8) := rfl
  have l3 (a : U8) : a <<< 3#i32 = ok (⟨a.bv <<< 3⟩ : U8) := rfl
  have l4 (a : U8) : a <<< 4#i32 = ok (⟨a.bv <<< 4⟩ : U8) := rfl
  rw [G_SPILL_256_loop, ite_eq_left h]
  simp only [mod, lift, bind_ok, r1, r3, l1, l3, l4, succ]
  change (Std.Array.update t i (output (r.bv.setWidth 8)) >>= fun a => G_SPILL_256_loop a j) = _
  rw [updated]
  exact Aeneas.Std.bind_ok _ _

def state (n : Nat) : Std.Array U8 32#usize :=
  tableArray (table.take n ++ List.replicate (32-n) 0#u8) (by
    rw [List.length_append,List.length_take,List.length_replicate,
      show table.length=32 by rfl]
    omega)


theorem state_val (n : Nat) : (state n).val =
    table.take n ++ List.replicate (32-n) 0#u8 := by simp [state, tableArray, Std.Array.make]

theorem update_state (i r : Std.Usize) (hi : i.val < 32) (hr : r.val = i.val % 16) :
    Std.Array.update (state i.val) i (output (r.bv.setWidth 8)) = ok (state (i.val+1)) := by
  have hlen : table.length = 32 := by simp [table]
  have h : (table.take i.val).length = i.val := by rw [List.length_take,hlen]; omega
  have h' : i.val < table.length := by omega
  have e : table[i.val] = output (r.bv.setWidth 8) := by
    simp only [table,List.getElem_map,List.getElem_range]
    rw [← hr]
    exact congrArg output (BitVec.ofNat_toNat 8 r.bv)
  have hget : (state i.val)[i]? ≠ none := by
    change (state i.val).val[i.val]? ≠ none
    rw [List.getElem?_eq_getElem (by rw [state_val,List.length_append,h,List.length_replicate]; omega)]
    simp
  unfold Std.Array.update
  split
  · contradiction
  · apply congrArg Result.ok
    apply Std.Array.ext
    rw [Std.Array.from_val]
    rw [state_val, state_val, List.take_succ_eq_append_getElem h', e,
      List.set_append_right _ _ (le_of_eq h), h, Nat.sub_self,
      show 32-i.val=32-(i.val+1)+1 by omega, List.replicate_succ]
    simp

theorem of_spec {T : Type} {v : Result T} {p : T → Prop}
    (h : WP.spec v p) : ∃ x, v = ok x ∧ p x := by
  cases v <;> simp_all

theorem step (i j r : Std.Usize) (hi : i.val < 32) (hr : r.val = i.val % 16)
    (hj : j.val = i.val + 1) :
    G_SPILL_256_loop (state i.val) i = G_SPILL_256_loop (state j.val) j := by
  have hmax : i.val + (1#usize : Std.Usize).val ≤ UScalar.max .Usize := by scalar_tac
  obtain ⟨z,hz,hval⟩ := of_spec (UScalar.add_spec hmax)
  have eq : z = j := UScalar.eq_of_val_eq (hval.trans hj.symm)
  subst z
  obtain ⟨w,hw,wval⟩ := of_spec (UScalar.rem_spec i (y:=16#usize) (by decide))
  have eqw : w = r := UScalar.eq_of_val_eq (wval.trans hr.symm)
  subst w
  rw [hj]
  exact table_step _ _ i j r hi hz hw (update_state i r hi hr)

theorem table_eq : G_SPILL_256 = ok (state 32) := by
  unfold G_SPILL_256
  change G_SPILL_256_loop (state (0#usize : Std.Usize).val) 0#usize = _
  rw [step 0#usize 1#usize 0#usize (by decide) rfl rfl]
  rw [step 1#usize 2#usize 1#usize (by decide) rfl rfl]
  rw [step 2#usize 3#usize 2#usize (by decide) rfl rfl]
  rw [step 3#usize 4#usize 3#usize (by decide) rfl rfl]
  rw [step 4#usize 5#usize 4#usize (by decide) rfl rfl]
  rw [step 5#usize 6#usize 5#usize (by decide) rfl rfl]
  rw [step 6#usize 7#usize 6#usize (by decide) rfl rfl]
  rw [step 7#usize 8#usize 7#usize (by decide) rfl rfl]
  rw [step 8#usize 9#usize 8#usize (by decide) rfl rfl]
  rw [step 9#usize 10#usize 9#usize (by decide) rfl rfl]
  rw [step 10#usize 11#usize 10#usize (by decide) rfl rfl]
  rw [step 11#usize 12#usize 11#usize (by decide) rfl rfl]
  rw [step 12#usize 13#usize 12#usize (by decide) rfl rfl]
  rw [step 13#usize 14#usize 13#usize (by decide) rfl rfl]
  rw [step 14#usize 15#usize 14#usize (by decide) rfl rfl]
  rw [step 15#usize 16#usize 15#usize (by decide) rfl rfl]
  rw [step 16#usize 17#usize 0#usize (by decide) rfl rfl]
  rw [step 17#usize 18#usize 1#usize (by decide) rfl rfl]
  rw [step 18#usize 19#usize 2#usize (by decide) rfl rfl]
  rw [step 19#usize 20#usize 3#usize (by decide) rfl rfl]
  rw [step 20#usize 21#usize 4#usize (by decide) rfl rfl]
  rw [step 21#usize 22#usize 5#usize (by decide) rfl rfl]
  rw [step 22#usize 23#usize 6#usize (by decide) rfl rfl]
  rw [step 23#usize 24#usize 7#usize (by decide) rfl rfl]
  rw [step 24#usize 25#usize 8#usize (by decide) rfl rfl]
  rw [step 25#usize 26#usize 9#usize (by decide) rfl rfl]
  rw [step 26#usize 27#usize 10#usize (by decide) rfl rfl]
  rw [step 27#usize 28#usize 11#usize (by decide) rfl rfl]
  rw [step 28#usize 29#usize 12#usize (by decide) rfl rfl]
  rw [step 29#usize 30#usize 13#usize (by decide) rfl rfl]
  rw [step 30#usize 31#usize 14#usize (by decide) rfl rfl]
  rw [step 31#usize 32#usize 15#usize (by decide) rfl rfl]
  rw [G_SPILL_256_loop, ite_eq_right (by decide)]
  rfl
