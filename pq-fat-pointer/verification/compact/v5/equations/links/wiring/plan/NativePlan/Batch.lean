module
public import NativePlan.Piece
@[expose] public section
namespace NativePlan
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup FlatProtocol FlatSpec
open RustEval.Window FatPointer.Wiring
open scoped FlatTranspose
noncomputable section
set_option maxRecDepth 2048

def inputs (s : Statement) (r : Roster s) (hs : Bytes) : List Input :=
  ((List.finRange s.seats.val).filter fun i => s.selected i.val).zipIdx.map
    (fun a => ⟨s.vote.identity.val,(r a.1).key.val,(hs.drop (80*a.2)).take 80,a.2⟩)

theorem all_plans (s : Statement) (r : Roster s) (hs : Bytes) :
    (inputs s r hs).map spec = selected s r hs := by
  rw [inputs,List.map_map];rfl

theorem gathered (p q : List E) (hp : 10 ≤ p.length) (hq : 10 ≤ q.length)
    (ss : List Input) :
    ∃ ps, ss.map spec = ps.map plan ∧ List.Forall₂ (Corresponds p q) ss ps := by
  induction ss with
  | nil => exact ⟨[],rfl,.nil⟩
  | cons s ss ih =>
    obtain ⟨a,h⟩ := entry p q hp hq s
    obtain ⟨ps,he,hr⟩ := ih
    refine ⟨a::ps,?_,.cons h hr⟩
    rw [List.map_cons,List.map_cons,h.1,he]

def dispatch (m : Window.Machine) (p q : List E) (c : Col → E) (s : Input) := do
  let t ← process m.toBackend p q s
  inspect m t c

theorem batch (m : Window.Machine) (p q : List E) (c : Col → E) (ss : List Input)
    (ps : List Piece) (h : List.Forall₂ (Corresponds p q) ss ps)
    (hf : ∀ a ∈ ps, fits p q a) :
    ss.map (dispatch m p q c) = ps.map (launch m p q c) := by
  induction h with
  | nil => rfl
  | @cons s a ss ps h _ ih =>
    rw [List.map_cons,List.map_cons,dispatch,launch,h.2 _ (hf a (by simp)),
      ih (fun b hb => hf b (by simp [hb]))]

def evaluate (m : Window.Machine) (ss : List Input) (p col q : Algebra.Point) :
    Option (Nat × Vector Nat 18) :=
  let jobs := ss.map (dispatch m (p.map ofScalar) (q.map ofScalar) (LinkRun.asColumns col))
  ((jobs.map LinkRun.observe).foldr Lookup.combine (some 0)).map encode

theorem callback (s : Statement) (r : Roster s) (hs : Bytes)
    (p col q : Algebra.Point) (hp : p.length = (shape s.signers.card).logCalls)
    (hc : col.length = 18) (hq : q.length = (shape s.signers.card).logCalls) :
    evaluate laptopX86 (inputs s r hs) p col q = Algebra.linkMap s r hs p col q ∧
    evaluate laptopApple (inputs s r hs) p col q = Algebra.linkMap s r hs p col q := by
  have hp' : (p.map ofScalar).length = (shape s.signers.card).logCalls := by simpa using hp
  have hq' : (q.map ofScalar).length = (shape s.signers.card).logCalls := by simpa using hq
  obtain ⟨ps,hplan,hr⟩ := gathered (p.map ofScalar) (q.map ofScalar)
    (hp'.symm ▸ le_max_left ..) (hq'.symm ▸ le_max_left ..) (inputs s r hs)
  rw [all_plans] at hplan
  have hf := fits_shape s r hs _ _ ps hplan hp' hq'
  have same (m : Window.Machine) :
      evaluate m (inputs s r hs) p col q = LinkRun.evaluate m ps p col q := by
    rw [evaluate,batch m _ _ _ _ _ hr hf,List.map_map]
    rfl
  rw [same,same]
  exact LinkRun.callback s r hs ps hplan p col q hp hc hq
end
end NativePlan
