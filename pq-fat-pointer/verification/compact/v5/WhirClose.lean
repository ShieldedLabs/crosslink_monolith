module
public import WhirAdvance

/-! Terminal rows and the terminal scalar equation are distinct guards.
    The early error stops before the final sumcheck. The terminal error
    carries a fully consumed record just like a successful return. -/
@[expose] public section
namespace Compact.Portable.WhirHost
open Aeneas Aeneas.Std Result FlatSpec FlatProtocol FlatProtocol.Algebra
open WhirDispatch RustChecked ScalarBridge WhirArithmetic WhirReads WhirDimensions
set_option maxHeartbeats 1800000
set_option maxRecDepth 2300

variable {S Err P D Q W : Type}
variable {r : Driver S Err E P D Q W} {m : Image S Err P D Q W}
variable {g : Shape} {first : Log} {basis : Weight}
variable {mu lanes : Usize} {v : FlatProtocol.Level}
variable {i : Nat} {s : S} {point : Point} {ds : List Pending} {glue : List Weight}
variable {events post : List Event} {rounds : List Round}

theorem close_exact (reader : Reads r m g first) (ops : Equations r m g first basis)
    (valid : ShapeAt g mu lanes) (hv : (levels g)[i]? = some v) (fit : Fits v)
    (cur : At m first s point ds events) (hp : point.length = before i)
    (history : Tracks g.mu ds glue)
    (claim : E) (root : D) (last : v.final = true)
    (layer_ok : (layer v.folds).run events = some (rounds,post)) (a : Close)
    (reads : a.Reads v post) (bound : m.authorized (m.digest root) v a.q) :
    let passed := matchesRows a v (rounds.map Round.t)
    let target := terminal a (point ++ rounds.map Round.t) glue basis (fold rounds (scalar claim))
    ∃ t, checked.close r s claim root mu lanes (v.folds == 6)
        (machine v.folds fit.1) (machine (v.depth - v.remaining) fit.2.1)
        (machine v.count fit.2.2) 6#usize =
        ok ((if passed then if target then .Ok () else .Err m.badTerminal else .Err m.badRows),t) ∧
      ∃ p ws, At m first t p ws (if passed then [] else a.last) := by
  have mem := List.mem_of_getElem? hv
  obtain ⟨xs,f,s₁,start,s₂,n,d,row,pad,foldRun,hx,xlen,folded,ext,st,off,total,t₂,dims⟩ :=
    begin_level reader valid hv fit cur hp layer_ok claim
  obtain ⟨len,shift,hl⟩ := dims.final last
  have small := ((ReaderLevel.level_bounds _ _ _ valid.range valid.width hv).2.2.2.2.2.2 last).1
  have fit32 : len.val ≤ 32 := by
    rw [hl]
    exact Nat.pow_le_pow_right (by decide) small
  obtain ⟨zs,s₃,residual,hz,hzn,t₃⟩ := reader.residual _ _ _ _ len a.residual _ t₂ fit32
    (by rw [hl]; exact reads.values)
  obtain ⟨s₄,grind,t₄⟩ := reader.grind _ _ _ _ _ t₃
  obtain ⟨qs,s₅,sampleQs,qi,t₅⟩ := reader.indices _ _ _ _ d (machine v.count fit.2.2)
    v a.q a.last t₄ mem ⟨_,bound⟩ reads.query dims.depth_eq rfl
  simp only [Query.suffix,last,ite_true] at t₅
  obtain ⟨ys,s₆,openRows,ordered,t₆⟩ := reader.merkle _ _ _ v a.q a.last root d row pad qs
    t₅ mem bound dims.depth_eq dims.row dims.leaf qi
  have check := ops.checkRows n zs xs qs ys a v mem last dims.remain hz (hzn.trans hl) xlen qi ordered
  rw [hx] at check
  simp only [checked.close,foldRun,ext,dims.remove,dims.add,dims.sizes,shift,residual,
    QUERY_GRINDING_BITS,grind,sampleQs,openRows,check,bind_ok,uncurry_apply_pair]
  cases passed : matchesRows a v (rounds.map Round.t) with
  | false =>
    simp only [Bool.false_eq_true,ite_false]
    exact ⟨s₆,rfl,_,_,t₆⟩
  | true =>
    have remain : (point ++ m.point xs).length + n.val = g.mu := by
      rw [←st,dims.remain,total]
    obtain ⟨tail,target,s₇,tailRun,tx,tl,tc,t₇⟩ := reader.sumcheck _ _ _ _ n a.tail [] f t₆
      (le_of_eq remain) (by rw [dims.remain]; exact reads.tail)
    obtain ⟨p,full,hp',good⟩ := ops.full _ _ _ tail t₇ (by rw [tl,remain])
    obtain ⟨head,init,spec⟩ := ops.initial _ _ _ p t₇ good
    obtain ⟨weight,sum,weightEq⟩ := terminal_weight r ops.field s₇ p ds (m.point p)
      (ops.lookup _ _ _ p t₇ good) g.mu good glue history basis head init spec
    obtain ⟨out,eval,evalEq⟩ := ops.eval zs tail (by rw [hzn,hl,tl,dims.remain]) (by rw [tl,dims.remain]; exact small)
    refine ⟨s₇,?_,_,_,t₇⟩
    simp only [ite_true,tailRun,full,sum,eval,ops.field.mul,ops.terminal,bind_ok,uncurry_apply_pair,
      times_scalar,weightEq,hp',hx,tx,evalEq,hz,tc,folded,terminal]
    rfl

end Compact.Portable.WhirHost
