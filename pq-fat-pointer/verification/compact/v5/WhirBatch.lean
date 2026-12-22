module
import all TapeBufferReader
public import WhirHost
public import WhirPowers

/-! Concrete host adapters for ordered, repeated queries. Once the
    single-row evaluator is related to the independent MLE, the extracted
    powers and weighted batch discharge both controller obligations. -/
@[expose] public section
namespace Compact.Portable.WhirBatch
open Aeneas Aeneas.Std Result alloc.vec ScalarBridge FlatSpec FlatProtocol FlatProtocol.Algebra
open WhirReads WhirDispatch WhirHost WhirPowers RustCheckedRows
set_option maxHeartbeats 1400000
set_option maxRecDepth 2000

abbrev VectorE := Vec E
abbrev Indices := Vec U64
abbrev Rows := Vec (Vec U64)

def point (xs : VectorE) : Point := xs.val.map scalar
def indices (qs : Indices) : List Nat := qs.val.map (·.val)

def Cell (v : FlatProtocol.Level) (xs : Vec U64) (bs : Bytes) : Prop :=
  bs.length = 8 * v.words ∧
  xs.val.map (·.val) = MerkleFrontier.leafWords v.words (ReadStore.width v) bs

def Opened (v : FlatProtocol.Level) (ys : Rows) (q : Query) : Prop :=
  q.rows.length = q.indices.length ∧ List.Forall₂ (Cell v) ys.val q.rows

def Powers (ws : VectorE) (q : Query) : Prop :=
  ∃ t, scalar t = q.mix ∧ ws.val = series t one q.indices.length

variable {S Err D : Type}

/-- This is the sole callback required to prove the ordered weighted
    sum. Its specification is for one padded row and one fold point. -/
def RowLaw (row : checked_rows.Row S) (g : Shape) : Prop :=
  ∀ (v : FlatProtocol.Level) (_ : v ∈ levels g) (xs : VectorE) (_ : (point xs).length = v.folds)
    (words : Vec U64) (bytes : Bytes), Cell v words bytes →
      ∃ y, Folded row (v.folds == 6) xs.deref words y ∧ scalar y = mle (Algebra.lanes v bytes) (point xs)

def native (row : checked_rows.Row S) (r : Driver S Err E VectorE D Indices Rows) :
    Driver S Err E VectorE D Indices Rows :=
  { r with
    powers := fun t qs => checked_rows.powers t qs.len
    batch := fun first rows xs ws => checked_rows.batch row first rows.deref xs.deref ws.deref }

def shapeImage (m : Image S Err VectorE D Indices Rows) : Image S Err VectorE D Indices Rows :=
  { m with point, indices, powers := Powers, opened := Opened }

private theorem every (row : checked_rows.Row S) (g : Shape) (law : RowLaw row g)
    (v : FlatProtocol.Level) (mem : v ∈ levels g) (xs : VectorE) (size : (point xs).length = v.folds)
    (ys : List (Vec U64)) (raw : List Bytes) (h : List.Forall₂ (Cell v) ys raw) :
    ∃ bs, List.Forall₂ (Folded row (v.folds == 6) xs.deref) ys bs ∧
      bs.map scalar = raw.map (fun b => mle (Algebra.lanes v b) (point xs)) := by
  induction h with
  | nil => exact ⟨[],.nil,rfl⟩
  | @cons w b words bytes head _ ih =>
    obtain ⟨y,call,eq⟩ := law v mem xs size w b head
    obtain ⟨tail,reads,correct⟩ := ih
    exact ⟨y::tail,.cons call reads,by rw [List.map_cons,List.map_cons,eq,correct]⟩

theorem from_rows (row : checked_rows.Row S) (r : Driver S Err E VectorE D Indices Rows)
    (m : Image S Err VectorE D Indices Rows) (g : Shape) (law : RowLaw row g) :
    Batching (native row r) (shapeImage m) g where
  powers t qs q v _ _ ht hq := by
    obtain ⟨ws,call,hs⟩ := TapeBufferReader.found (WhirPowers.powers t qs.len)
    have len : qs.len.val = q.indices.length := by
      change indices qs = q.indices at hq
      rw [←hq,indices,List.length_map]
      rfl
    exact ⟨ws,call,t,ht,by rw [hs,len]⟩
  batch ys xs ws q v mem opened length powers := by
    obtain ⟨count,layout⟩ := opened
    obtain ⟨t,ht,weights⟩ := powers
    obtain ⟨answers,paired,values⟩ := every row g law v mem xs length _ _ layout
    have len : answers.length = q.indices.length := paired.length_eq.symm.trans
      (layout.length_eq.trans count)
    refine ⟨horner answers t,?_,?_⟩
    · apply WhirPowers.batch row (v.folds == 6) ys.deref xs.deref ws.deref t answers
      · simpa only [alloc.vec.Vec.deref,Slice.from_val] using paired
      · rw [alloc.vec.Vec.deref,Slice.from_val,len]
        exact weights
    · rw [horner_correct,values,ht]
      rfl

end Compact.Portable.WhirBatch
