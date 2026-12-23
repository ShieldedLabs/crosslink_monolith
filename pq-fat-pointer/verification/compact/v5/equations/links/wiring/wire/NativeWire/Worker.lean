module
public import NativeWire.Tables
@[expose] public section
namespace NativeWire
open Aeneas Aeneas.Std Result ScalarBridge RustEval RustEval.Lookup FlatProtocol FlatSpec
open Compact.Portable RustPilot RustLinksTape RustEval.Window FatPointer.Wiring
open RustPackDot (value)
open scoped FlatTranspose
noncomputable section
set_option maxRecDepth 2048
set_option maxHeartbeats 450000

abbrev Output := Option (E × List E)

def work (m : Machine) (random eq : Prepared) (c : Col → E)
    (s : NativePlan.Input) : Result Output := do
  let rs ← read m.toBackend random (561*s.index) 561
  let es ← read m.toBackend eq (561*s.index) 561
  let ds ← chunks m.toBackend (fun i => rs[i]?.getD zero)
    (fun i => es[i]?.getD zero) 0 561
  let t ← NativePlan.build s (toGrid rs) (toGrid es) (toGrid ds)
  inspect m t c

theorem work_ok (m : Machine) (p q : List E) (c : Col → E) (s : NativePlan.Input) :
    work m (expected p) (expected q) c s = NativePlan.dispatch m p q c s := by
  simp only [work,read_ok,NativePlan.dispatch,NativePlan.process,bind_tc_eq,Std.bind_assoc]

theorem all_ok (m : Machine) (p q : List E) (c : Col → E) (ss : List NativePlan.Input)
    (ps : List Piece) (h : List.Forall₂ (NativePlan.Corresponds p q) ss ps)
    (hp : 10 ≤ p.length) (hq : 10 ≤ q.length)
    (hf : ∀ a ∈ ps, fits p q a) :
    ∀ s ∈ ss, ∃ v, NativePlan.dispatch m p q c s = ok v := by
  induction h with
  | nil => simp
  | @cons s a ss ps h _ ih =>
    intro x hx
    rcases List.mem_cons.mp hx with rfl | h'
    · have ha := hf a (by simp)
      let rs := rows p a.index
      let es := rows q a.index
      have hdiag : ∀ i : Row, RustEval.get (diag rs es) i = RustEval.get rs i * RustEval.get es i := by
        intro i; rw [diag,read_make]
      obtain ⟨t,ht,_⟩ := run_ok (init_ok rs es (diag rs es) a.sharedKey hdiag) a.commands
      have he : execute p q a = ok t := ht
      refine ⟨(Lookup.checked t c).map Window.toList,?_⟩
      rw [NativePlan.dispatch,h.2 _ ha,worker_ok _ _ _ _ hp hq ha,he,bind_tc_eq,bind_ok,inspect_ok]
    · exact ih (fun b hb => hf b (by simp [hb])) x h'

def gather (run : NativePlan.Input → Result Output) : List NativePlan.Input → Result (Option Amount)
  | [] => ok (some 0)
  | x::xs => do
    let v ← run x
    match v with
    | none => ok none
    | some z =>
      let rest ← gather run xs
      ok (Lookup.combine (some (LinkRun.recover z)) rest)

theorem gather_ok (run : NativePlan.Input → Result Output) (ss : List NativePlan.Input)
    (h : ∀ s ∈ ss, ∃ v, run s = ok v) :
    gather run ss = ok (((ss.map run).map LinkRun.observe).foldr Lookup.combine (some 0)) := by
  induction ss with
  | nil => rfl
  | cons s ss ih =>
    obtain ⟨v,hv⟩ := h s (by simp)
    cases v with
    | none =>
      rw [gather,hv,bind_ok,List.map_cons,hv,List.map_cons,List.foldr_cons]
      rfl
    | some z =>
      simp only [gather,hv,bind_ok,ih (fun x hx => h x (by simp [hx])),List.map_cons,
        List.foldr_cons]
      rfl
end
end NativeWire
