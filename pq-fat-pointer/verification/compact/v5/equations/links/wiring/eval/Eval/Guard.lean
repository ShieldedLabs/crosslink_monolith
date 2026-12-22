module
public import Eval.Funs
public import WireGuard
@[expose] public section
namespace RustEval
open Aeneas Aeneas.Std Result ScalarBridge FatPointer
noncomputable section

abbrev Row := Fin 561
abbrev Idx := Std.Usize
abbrev Vec (n : Idx) (T : Type) := Std.Array T n

variable {T : Type} {n : Idx}

def get (a : Vec n T) (i : Fin n.val) : T := a.val[i.val]'(by rw [a.property]; exact i.isLt)
def put (a : Vec n T) (i : Fin n.val) (v : T) : Vec n T :=
  Std.Array.from (a.val.set i.val v) (by simp only [List.length_set,a.property])

theorem get_put (a : Vec n T) (i j : Fin n.val) (v : T) :
    get (put a i v) j = if j = i then v else get a j := by
  simp only [get,put,Std.Array.from_val,List.getElem_set, Fin.ext_iff, eq_comm]

theorem ix (a : Vec n T) (i : Idx) (h : i.val < n.val) :
    Std.Array.index_usize a i = ok (get a ⟨i.val,h⟩) := by
  obtain ⟨x,hx,rfl⟩ := RustYmm.of_spec (Std.Array.index_usize_spec a i
    (by change i.val < a.val.length; rw [a.property]; exact h))
  exact hx

theorem ix_mut (a : Vec n T) (i : Idx) (h : i.val < n.val) :
    Std.Array.index_mut_usize a i = ok (get a ⟨i.val,h⟩,put a ⟨i.val,h⟩) := by
  simp only [Std.Array.index_mut_usize,ix a i h,Bind.bind,bind_ok]
  rfl

theorem inc (i : Idx) (h : i.val < 18) :
    ∃ q : Idx, i + 1#usize = ok q ∧ q.val = i.val + 1 := by
  have bound : i.val + (1#usize : Idx).val ≤ UScalar.max .Usize := by scalar_tac
  exact RustYmm.of_spec (UScalar.add_spec bound)

def guard (d : Destinations) : WireGuard.Destinations 561 :=
  ⟨fun i => (get d.seen i).bv,d.overlap.bv⟩

theorem subtract_one (x : U32) (k : Nat) (h : k ≤ 8) (hx : x.bv = 1#32 <<< k) :
    ∃ y, x - 1#u32 = ok y ∧ y.bv = (1#32 <<< k) - 1#32 := by
  have xv : x.val = (1#32 <<< k).toNat := by rw [← hx]; rfl
  have lower : (1#u32 : U32).val ≤ x.val := by
    rw [xv]
    have t : ∀ n : Fin 9, (1#u32 : U32).val ≤ (1#32 <<< n.val).toNat := by decide +kernel
    exact t ⟨k, by omega⟩
  obtain ⟨y,hy,yv,_⟩ := RustYmm.of_spec (UScalar.sub_spec lower)
  refine ⟨_,hy,?_⟩
  apply BitVec.eq_of_toNat_eq
  rw [UScalar.bv_toNat,yv,xv]
  have t : ∀ n : Fin 9, (1#32 <<< n.val).toNat - (1#u32 : U32).val =
      ((1#32 <<< n.val) - 1#32).toNat := by decide +kernel
  exact t ⟨k, by omega⟩

theorem mark_ok (d : Destinations) (i j n : Idx)
    (hi : i.val < 561) (hn : n.val ≤ 8) (hj : j.val + n.val ≤ 18) :
    ∃ d', d.mark_span i j n = ok d' ∧
      guard d' = WireGuard.markSpan (guard d) ⟨i.val,hi⟩ j.val n.val := by
  obtain ⟨x,hx,_,xv⟩ := RustYmm.of_spec (UScalar.ShiftLeft_spec 1#u32 n _
      (by change n.val < 32; omega) rfl)
  obtain ⟨y,hy,yv⟩ := subtract_one x n.val hn xv
  obtain ⟨z,hz,_,zv⟩ := RustYmm.of_spec (UScalar.ShiftLeft_spec y j _
      (by change j.val < 32; omega) rfl)
  have bits : z.bv = WireGuard.spanMask j.val n.val := by rw [zv,yv]; rfl
  let row : Row := ⟨i.val,hi⟩
  let word := get d.seen row
  obtain ⟨a,ha,rfl⟩ := RustYmm.of_spec (Std.Array.update_spec d.seen i (word ||| z)
    (by change i.val < d.seen.val.length; rw [d.seen.property]; exact hi))
  simp only [Destinations.mark_span,hx,bind_ok,hy,hz,ix d.seen i hi,lift]
  rw [ha,bind_ok]
  refine ⟨_,rfl,?_⟩
  change guard ⟨put d.seen row (word ||| z), d.overlap ||| (word &&& z)⟩ = _
  simp only [guard, WireGuard.markSpan, WireGuard.Destinations.mk.injEq,
    UScalar.bv_or,UScalar.bv_and,bits]
  refine ⟨?_,rfl⟩
  funext p
  simp only [get_put]
  split
  · subst p; rw [← bits]; exact UScalar.bv_or word z
  · rfl
end
end RustEval
