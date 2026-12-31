module
public import NativePlan.Forest
@[expose] public section
namespace NativePlan
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup RustCall FlatProtocol PlanCost
noncomputable section
set_option maxRecDepth 2048

def buffer (xs : Nodes) : QuadStep.Buffer :=
  if h : xs.length = 16 then
    Std.Slice.from (xs.map (Option.map idx)) (by rw [List.length_map,h];scalar_tac)
  else Std.Slice.from [] (by simp)

theorem decoded (xs : Nodes) (hv : ChainStep.valid xs) (hl : xs.length = 16) :
    QuadStep.decode (buffer xs) = xs := by
  rw [QuadStep.decode,buffer,dite_eq_left hl,Std.Slice.from_val,List.map_map]
  refine (List.map_congr_left (g := id) ?_).trans (by simp)
  intro x hx
  cases x with
  | none => rfl
  | some v =>
    have h := hv _ hx v rfl
    exact congrArg some (idx_eq v (by omega))

def crown (ht : Nat) (roots : Nodes) : Flow Nat := fun b => do
  let u ← QuadStep.root QuadStep.eval (QuadStep.back b) (buffer roots.reverse)
    (word (7 <<< 54 ||| ht <<< 4)) 2#u32
  ok (u.1.val, QuadStep.pass u.2.1)

theorem crown_ok {k : Key} {key : FlatSpec.Bytes} (hk : matchesKey k key)
    (ht : Nat) (hh : ht < 2^30) (roots : Nodes)
    (hv : ChainStep.valid roots) (hl : roots.length = 16) :
    Align (crown ht roots) (Algebra.quad key roots.reverse (7*2^54+ht*16) 2 2)
      k k 196 201 (fun i => i < 561) := by
  intro r e xs b bk bn record
  have vr : ChainStep.valid roots.reverse := by simpa [ChainStep.valid] using hv
  have hd := decoded roots.reverse vr (by simpa)
  have len : (buffer roots.reverse).val.length = 16 := by
    rw [← QuadStep.decode_length,hd,List.length_reverse,hl]
  obtain ⟨a,ha,ab⟩ := QuadStep.fors_base ht hh
  have hw := word_eq _ ab
  obtain ⟨i,t,buf,cs,ht',hi,tn,tk,ta,tr,tp⟩ :=
    QuadStep.quad_correct (QuadStep.back b) (buffer roots.reverse) 2
      (word (7*2^54+ht*16)) 2#u32 key (by change matchesKey b.key key;rw [bk];exact hk)
      (by rw [len];change b.next.val+5 ≤ 561;omega)
      (by rw [hw];exact ha) (by decide) (by decide) (by decide)
      (by rw [hd]; exact ChainStep.valid_quad vr) len (by rw [len];decide) record
  simp only [hd,hw,show (2#u32:U32).val = 2 by rfl] at tp
  rw [len] at tn
  change t.next.val = b.next.val+5 at tn
  refine ⟨i.val,QuadStep.pass t,cs,?_,hi,?_,tk.trans bk,ta,tr,tp⟩
  · simp only [crown,StateT.run,a,ht',bind_ok]
  · change t.next.val = 201;omega
end
end NativePlan
