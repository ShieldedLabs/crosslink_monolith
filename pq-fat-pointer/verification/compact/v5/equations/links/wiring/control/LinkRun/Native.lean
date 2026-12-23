module
public import LinkRun.Normalize
@[expose] public section
namespace LinkRun
open FlatProtocol FlatProtocol.Algebra FlatSpec ScalarBridge RustEval RustEval.Lookup
open RustEval.Window FatPointer.Wiring
open scoped FlatTranspose
noncomputable section

def recover (z : E × List E) : Amount :=
  (z.1,fun j => z.2[j.val]?.getD zero)

theorem recover_list (z : Amount) : recover (Window.toList z) = z := by
  apply Prod.ext
  · rfl
  · funext j
    have h : j.val < (List.finRange 18).length := by simp [j.isLt]
    simp only [recover,Window.toList,List.getElem?_map,List.getElem?_eq_getElem h,
      List.getElem_finRange,Option.map_some,Option.getD_some]
    rfl

def observe (v : Aeneas.Std.Result (Option (E × List E))) : Option Amount :=
  match v.match with
  | .ok x => x.map recover
  | _ => none

theorem observe_ok (z : Option Amount) :
    observe (.ok (z.map Window.toList)) = z := by
  cases z <;> simp [observe,recover_list]

def batchValue (m : Machine) (ps : List Piece) (p q : List E) (c : Col → E) :=
  (ps.map fun a => observe (launch m p q c a)).foldr combine (some 0)

theorem gathered (m : Machine) (p q : List E) (c : Col → E) {ps : List Piece} {ts : List Evaluation}
    (h : List.Forall₂ (fun a t =>
      launch m p q c a = .ok ((checked t c).map Window.toList)) ps ts) :
    batchValue m ps p q c = merge c ts := by
  induction h with
  | nil => rfl
  | cons h _ ih =>
    unfold batchValue at *
    rw [List.map_cons,List.foldr_cons,h,observe_ok,ih,merge_cons]

def evaluate (m : Machine) (ps : List Piece) (p col q : Point) : Option (Scalar × Vector Scalar 18) :=
  (batchValue m ps (p.map ofScalar) (q.map ofScalar) (asColumns col)).map encode

theorem callback (s : Statement) (r : Roster s) (hs : Bytes) (ps : List Piece)
    (schedule : selected s r hs = ps.map plan)
    (p col q : Point) (hp : p.length = (shape s.signers.card).logCalls) (hc : col.length = 18)
    (hq : q.length = (shape s.signers.card).logCalls) :
    evaluate laptopX86 ps p col q = linkMap s r hs p col q ∧
    evaluate laptopApple ps p col q = linkMap s r hs p col q := by
  obtain ⟨ts,ht,eq⟩ := host_agreement s r hs (p.map ofScalar) (q.map ofScalar)
    (asColumns col) ps schedule (by simpa using hp) (by simpa using hq)
  have same := (eq _).mp (merge_reduced _ _)
  rw [link_norm _ _ _ _ _ _ hc] at same
  unfold evaluate
  rw [gathered _ _ _ _ (ht.imp (fun _ _ h => h.1)),
    gathered _ _ _ _ (ht.imp (fun _ _ h => h.2))]
  exact ⟨same.symm,same.symm⟩
end
end LinkRun
