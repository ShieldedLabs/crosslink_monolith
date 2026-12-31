module
public import QuorumAdd

@[expose] public section
namespace RustFullQuorum
open Aeneas Aeneas.Std Result WP
open Compact.Full.Quorum (word comparator)
noncomputable section
set_option maxRecDepth 3600
set_option maxHeartbeats 2400000

abbrev Row := Array ops.W 11#usize
abbrev Rows := core.iter.adapters.enumerate.Enumerate (core.slice.iter.Iter Row)

def stake (row : Row) : Nat := row.val[6]'(by have := row.property; simp_all)

def total (rows : List Row) : Nat := (rows.map stake).sum

def selected (st : ops.Statement) : Nat → List Row → Nat
  | _, [] => 0
  | i, row :: rest =>
    (if st.context i then stake row else 0) + selected st (i+1) rest

def unselected (st : ops.Statement) : Nat → List Row → Nat
  | _, [] => 0
  | i, row :: rest =>
    (if st.context i then 0 else stake row) + unselected st (i+1) rest

theorem partition (st : ops.Statement) (i : Nat) (rows : List Row) :
    selected st i rows + unselected st i rows = total rows := by
  induction rows generalizing i with
  | nil => rfl
  | cons row rest ih =>
    cases pick : st.context i <;> simp [selected,unselected,total,pick] at ih ⊢ <;>
      rw [← ih (i+1)] <;> omega

def remaining (it : Rows) : List Row := it.iter.slice.val.drop it.iter.i

private theorem head_word (row : Row) : Array.index_usize row 6#usize = ok (stake row) := by
  obtain ⟨x,run,wordEq⟩ := found (Array.index_usize_spec row 6#usize (by scalar_tac))
  rw [run, wordEq]
  rfl

private theorem castSeat (i : Usize) (fits : i.val < 1024) :
    (UScalar.cast .U16 i).val = i.val := by scalar_tac

abbrev iterator := core.iter.traits.iterator.IteratorSliceIter Row

theorem step_rows (it : Rows) (find : it.iter.i < it.iter.slice.val.length)
    (count : it.count.val = it.iter.i) (_max : it.iter.slice.val.length ≤ 1024) :
    ∃ next,
      core.iter.adapters.enumerate.IteratorEnumerate.next iterator it =
        ok (some (it.count,it.iter.slice.val[it.iter.i]),next) ∧
      next.iter.slice = it.iter.slice ∧ next.iter.i = it.iter.i + 1 ∧
      next.count.val = it.count.val + 1 := by
  let more := { it.iter with i := it.iter.i + 1 }
  have step : it.iter.i < it.iter.slice.len := by simpa using find
  have get : iterator.next it.iter ⦃ r =>
      r.1 = some it.iter.slice.val[it.iter.i] ∧ r.2 = more ⦄ := by
    change core.slice.iter.IteratorSliceIter.next it.iter ⦃ r => _ ⦄
    rw [core.slice.iter.IteratorSliceIter.next,dite_eq_left step,spec_ok]
    exact ⟨rfl,rfl⟩
  obtain ⟨⟨o,next⟩,call,defined⟩ := found
    (core.iter.adapters.enumerate.IteratorEnumerate.next_some_spec iterator it _ more get
      (by scalar_tac))
  have ⟨h₀,h₁,h₂⟩ := defined
  exact ⟨next,h₀ ▸ call,by rw [h₁],by rw [h₁],h₂⟩

theorem end_rows (it : Rows) (done : it.iter.slice.val.length ≤ it.iter.i) :
    ∃ next, core.iter.adapters.enumerate.IteratorEnumerate.next iterator it = ok (none,next) := by
  have stop : ¬it.iter.i < it.iter.slice.len := by scalar_tac
  have get : iterator.next it.iter ⦃ r => r.1 = none ∧ r.2 = it.iter ⦄ := by
    change core.slice.iter.IteratorSliceIter.next it.iter ⦃ r => _ ⦄
    rw [core.slice.iter.IteratorSliceIter.next,dite_eq_right stop,spec_ok]
    exact ⟨rfl,rfl⟩
  obtain ⟨⟨o,next⟩,run,h⟩ := found
    (core.iter.adapters.enumerate.IteratorEnumerate.next_none_spec iterator it it.iter get)
  exact ⟨next,h.1 ▸ run⟩

theorem rows_checked (b : ops.Builder) (st : ops.Statement) (it : Rows)
    (yes no : Array ops.W 74#usize) (ys ns : List Bool)
    (yv : yes.val = ys.map Bool.toNat) (nv : no.val = ns.map Bool.toNat)
    (count : it.count.val = it.iter.i) (max : it.iter.slice.val.length ≤ 1024)
    (widths : ∀ row ∈ remaining it, stake row < 2^64)
    (fits : word ys + word ns + total (remaining it) < 2^74) :
    (if ∀ row ∈ remaining it, stake row ≠ 0 then
      ∃ y n ys' ns', quorum_loop0 it b st yes no = ok (y,n) ∧
        y.val = ys'.map Bool.toNat ∧ n.val = ns'.map Bool.toNat ∧
        word ys' = word ys + selected st it.iter.i (remaining it) ∧
        word ns' = word ns + unselected st it.iter.i (remaining it)
    else quorum_loop0 it b st yes no = fail .panic) := by
  classical
  by_cases inside : it.iter.i < it.iter.slice.val.length
  · let row := it.iter.slice.val[it.iter.i]'inside
    obtain ⟨next,draw,src,position,counted⟩ := step_rows it inside count max
    have tail : remaining next = it.iter.slice.val.drop (it.iter.i+1) := by
      simp only [remaining,src,position]
    have entries : remaining it = row :: remaining next := by
      rw [tail,remaining,List.drop_eq_getElem_cons inside]
    have nextCount : next.count.val = next.iter.i := by rw [counted,count,position]
    have nextMax : next.iter.slice.val.length ≤ 1024 := by rw [src]; exact max
    have every : ∀ x ∈ remaining next, stake x < 2^64 := by
      intro x h
      exact widths x (by rw [entries]; simp [h])
    have weightWide : stake row < 2^64 := widths row (by rw [entries]; simp)
    have raw : total (remaining it) = stake row + total (remaining next) := by
      rw [entries, total]
      rfl
    have seat : (UScalar.cast .U16 it.count).val = it.iter.i := by
      rw [castSeat it.count (by omega),count]
    have runStep : quorum_loop0 it b st yes no = (do
        let weight ← Array.index_usize row 6#usize
        ops.W.nonzero weight
        let ordinal ← lift (UScalar.cast .U16 it.count)
        let chosen ← ops.Context.selected st.context ordinal
        let (old,back) ← if chosen then ok (yes,fun a => (a,no)) else ok (no,fun a => (yes,a))
        let state ← add b old weight
        let (y,n) := back state
        quorum_loop0 next b st y n) := by
      rw [quorum_loop0,draw,bind_ok]
      rfl
    rw [runStep,head_word,bind_ok]
    by_cases live : stake row ≠ 0
    · rw [ops.W.nonzero,ite_eq_left live,bind_ok,lift,bind_ok,ops.Context.selected,seat,bind_ok]
      by_cases chosen : st.context it.iter.i
      · rw [ite_eq_left chosen,bind_ok]
        simp only [uncurry_apply_pair]
        obtain ⟨y,ys',call,view,val⟩ := add_word b yes ys yv (stake row) weightWide (by rw [raw] at fits; omega)
        rw [call,bind_ok]
        have nextFit : word ys' + word ns + total (remaining next) < 2^74 := by
          rw [raw] at fits
          rw [val]
          omega
        have suffix := rows_checked b st next y no ys' ns view nv nextCount nextMax every nextFit
        rw [entries]
        by_cases all : ∀ x ∈ remaining next, stake x ≠ 0
        · have good : ∀ x ∈ row :: remaining next, stake x ≠ 0 :=
            fun x h => (List.mem_cons.mp h).elim (fun e => e ▸ live) (all x)
          rw [ite_eq_left good]
          rw [ite_eq_left all] at suffix
          obtain ⟨aa,bb,Y,N,answer,sa,sb,sya,snb⟩ := suffix
          rw [position,val] at sya
          refine ⟨aa,bb,Y,N,answer,sa,sb,?_,?_⟩
          · simpa [selected,chosen,Nat.add_assoc] using sya
          · simpa [unselected,chosen,position] using snb
        · have bad : ¬∀ x ∈ row :: remaining next, stake x ≠ 0 :=
            fun h => all fun x hx => h x (by simp [hx])
          rw [ite_eq_right bad]
          simpa only [ite_eq_right all] using suffix
      · rw [ite_eq_right chosen,bind_ok]
        simp only [uncurry_apply_pair]
        obtain ⟨n,ns',call,view,val⟩ := add_word b no ns nv (stake row) weightWide (by rw [raw] at fits; omega)
        rw [call,bind_ok]
        have nextFit : word ys + word ns' + total (remaining next) < 2^74 := by
          rw [raw] at fits
          rw [val]
          omega
        have suffix := rows_checked b st next yes n ys ns' yv view nextCount nextMax every nextFit
        rw [entries]
        by_cases all : ∀ x ∈ remaining next, stake x ≠ 0
        · have good : ∀ x ∈ row :: remaining next, stake x ≠ 0 :=
            fun x h => (List.mem_cons.mp h).elim (fun e => e ▸ live) (all x)
          rw [ite_eq_left good]
          rw [ite_eq_left all] at suffix
          obtain ⟨aa,bb,Y,N,answer,sa,sb,sya,snb⟩ := suffix
          rw [position,val] at snb
          refine ⟨aa,bb,Y,N,answer,sa,sb,?_,?_⟩
          · simpa [selected,chosen,position] using sya
          · simpa [unselected,chosen,Nat.add_assoc] using snb
        · have bad : ¬∀ x ∈ row :: remaining next, stake x ≠ 0 :=
            fun h => all fun x hx => h x (by simp [hx])
          rw [ite_eq_right bad]
          simpa only [ite_eq_right all] using suffix
    · have bad : ¬∀ x ∈ remaining it, stake x ≠ 0 := fun h => live (h row (by rw [entries]; simp))
      rw [ite_eq_right bad,ops.W.nonzero,ite_eq_right live]
      simp
  · have stop : it.iter.slice.val.length ≤ it.iter.i := by omega
    obtain ⟨next,empty⟩ := end_rows it stop
    have rest : remaining it = [] := List.drop_eq_nil_of_le stop
    rw [quorum_loop0,empty,bind_ok,rest]
    simp [selected,unselected,yv,nv]
    exact ⟨ys,rfl,ns,rfl,rfl,rfl⟩
termination_by it.iter.slice.val.length - it.iter.i
decreasing_by all_goals (rw [src,position]; omega)

end
end RustFullQuorum
