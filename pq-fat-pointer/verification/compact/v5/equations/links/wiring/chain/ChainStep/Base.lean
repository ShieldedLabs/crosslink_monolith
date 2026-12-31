module
public import PlanCalls.Selected
public import QuadStep.Correct
public import ChainStep.Funs
@[expose] public section
namespace ChainStep
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup RustCall FlatProtocol PlanCost
noncomputable section
set_option maxRecDepth 2048

def eval : Wiring Evaluation := ⟨apply_zero,apply_key,apply_fix,apply_copy⟩

def pass (b : Builder Evaluation) : RustCall.Builder Evaluation := ⟨b.sink,b.key,b.next⟩
def back (b : RustCall.Builder Evaluation) : Builder Evaluation := ⟨b.sink,b.key,b.next⟩

theorem call_eq (b : Builder Evaluation) (v : U64) (n : Idx) :
    b.call eval v n =
      (do let r ← RustCall.root RustCall.evaluation (pass b) v n
          ok (r.1,back r.2)) := by
  simp only [Builder.call,RustCall.root,RustCall.Builder.call,eval,RustCall.evaluation,
    pass,back,Std.bind_assoc,bind_ok]
  rfl

abbrev Heads := Vec 64#usize (Option Idx)
abbrev Digits := Vec 64#usize U8
def decode (hs : Heads) : Nodes := hs.val.map (Option.map (fun j => j.val))
def digits (ds : Digits) : List Nat := ds.val.map (fun d => d.val)
def good (x : Option Nat) := ∀ i, x = some i → i < 561
def valid (xs : Nodes) := ∀ x ∈ xs, good x

theorem valid_quad {xs : Nodes} (h : valid xs) : QuadStep.Valid xs := by
  intro i v hv
  have inside : i < xs.length := by
    by_contra! hn
    rw [QuadStep.read,List.getElem?_eq_none hn] at hv
    contradiction
  rw [QuadStep.read,List.getElem?_eq_getElem inside] at hv
  exact h _ (List.getElem_mem inside) v hv

theorem read (hs : Heads) (c : Idx) (hc : c.val < 64)
    (ps qs : Nodes) (v : Option Nat) (hp : ps.length = c.val)
    (h : decode hs = ps ++ v :: qs) :
    ∃ x, Std.Array.index_usize hs c = ok x ∧ x.map (fun y => y.val) = v := by
  refine ⟨_,ix hs c hc,?_⟩
  have hi : c.val < hs.val.length := by rw [hs.property];exact hc
  have e : (decode hs)[c.val]? = some v := by
    rw [h,List.getElem?_append,ite_eq_right (by omega),hp,Nat.sub_self];rfl
  rw [decode,List.getElem?_map,List.getElem?_eq_getElem hi] at e
  exact Option.some.inj e

theorem change_head (hs : Heads) (c i : Idx) (hc : c.val < 64)
    (ps qs : Nodes) (v : Option Nat) (hp : ps.length = c.val)
    (h : decode hs = ps ++ v :: qs) :
    ∃ t, Std.Array.update hs c (some i) = ok t ∧ decode t = ps ++ some i.val :: qs := by
  obtain ⟨t,ht,rfl⟩ := RustYmm.of_spec (Std.Array.update_spec hs c (some i)
    (by change c.val < hs.val.length; rw [hs.property]; exact hc))
  refine ⟨_,ht,?_⟩
  rw [decode,Std.Array.set_val_eq,List.map_set]
  unfold decode at h
  rw [h,List.set_append_right _ _ (le_of_eq hp),hp,Nat.sub_self];rfl

def addr (base bits j : U64) := base ||| bits ||| j

theorem counter (base j : U64) (c : Idx)
    (align : 256 ∣ base.val) (hc : c.val < 64) (hj : j.val < 4) :
    ∃ bits, UScalar.cast .U64 c <<< 2#i32 = ok bits ∧
      (addr base bits j).val = base.val + c.val * 4 + j.val := by
  obtain ⟨bits,hb,bv,_⟩ := RustYmm.of_spec (UScalar.ShiftLeft_IScalar_spec
    (UScalar.cast .U64 c) 2#i32 _ (by decide) (by decide) rfl)
  have cv : (UScalar.cast .U64 c).val = c.val := by
    rw [UScalar.cast_val_mod_pow_of_inBounds_eq _ _ (by scalar_tac)]
  rw [cv,show (2#i32 : I32).toNat = 2 by rfl,Nat.shiftLeft_eq,show UScalar.size .U64 = 2^64 by scalar_tac,
    Nat.mod_eq_of_lt (by omega)] at bv
  refine ⟨bits,hb,?_⟩
  have b1 : 4 ∣ base.val := dvd_trans (by decide : 4 ∣ 256) align
  have b2 := Nat.dvd_add b1 (dvd_mul_left 4 c.val)
  rw [addr,UScalar.val_or,UScalar.val_or,bv,PathStep.high_low _ _ 8 align (by omega),
    PathStep.high_low _ _ 2 b2 hj]
end
end ChainStep
