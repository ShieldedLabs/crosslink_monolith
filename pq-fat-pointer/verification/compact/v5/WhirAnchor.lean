module
public import WhirSegments
public import WhirVisit

/-! A segment records the old root and the complete opening capture at
    each level. Distinct remaining dimensions are checked against the
    configured profile, so the roots need no collision or validity premise. -/
@[expose] public section
namespace Compact.Portable.WhirFlow
open FlatSpec FlatProtocol WhirHost WhirReads WhirTape
set_option maxHeartbeats 1100000

def Bound (roots : Roots) (root : Bytes) (v : FlatProtocol.Level) (q : Query) : Prop :=
  roots v.remaining = root ∧ ∃ c d, Capture root v q c d

variable {roots : Roots} {vs : List FlatProtocol.Level} {v : FlatProtocol.Level}
    {root : Bytes} {es : List Event} {c d : Cursor}

theorem forgetBinding (h : Tape (Bound roots) vs root es) : Tape Authorized vs root es := by
  induction h with
  | advance more layers inputs bound _ later =>
    obtain ⟨a,b,captured⟩ := bound.2
    exact .advance more layers inputs ⟨a,b,captured.checked⟩ later
  | close last layers inputs bound =>
    obtain ⟨a,b,captured⟩ := bound.2
    exact .close last layers inputs ⟨a,b,captured.checked⟩

def Anchored (roots : Roots) (vs : List FlatProtocol.Level) (root : Bytes)
    (c d : Cursor) : Prop :=
  SegmentFor (Bound roots) vs root c d ∧ (c.ground = none → Travel roots c d)

theorem Anchored.forget (h : Anchored roots vs root c d) : Segment vs root c d := by
  obtain ⟨es,eq,tape⟩ := h.1
  exact ⟨es,eq,forgetBinding tape⟩

theorem Anchored.events (h : Anchored roots vs root c d) (clean : c.ground = none) :
    ∃ es, Flow roots c es d ∧ Tape (Bound roots) vs root es := by
  obtain ⟨es,eq,tape⟩ := h.1
  exact ⟨es,(h.2 clean).emit eq,tape⟩

theorem distinct (g : Shape) (range : 18 ≤ g.mu ∧ g.mu ≤ 30) (i : Nat)
    (hv : (levels g)[i]? = some v) (ht : (levels g).drop (i+1) = vs)
    {w : FlatProtocol.Level} (hw : w ∈ vs) : w.remaining ≠ v.remaining := by
  rw [←ht] at hw
  obtain ⟨j,atJ⟩ := List.mem_iff_getElem?.mp hw
  rw [List.getElem?_drop] at atJ
  have a := (WhirDispatch.profile _ _ _ hv).2.1
  have b := (WhirDispatch.profile _ _ _ atJ).2.1
  have lt := List.getElem?_eq_some_iff.mp atJ
  obtain ⟨lt,_⟩ := lt
  simp only [levels,List.length_map,List.length_zipIdx] at lt
  have count := (ReaderLevel.query_bounds g.mu range).1
  omega

end Compact.Portable.WhirFlow
