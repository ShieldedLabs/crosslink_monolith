module
public import WhirHost

/-! Nonterminal evaluation. The controller picks every argument itself.
    This proof composes the per-operation interfaces in WhirHost. -/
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
variable {events post rest : List Event} {rounds : List Round}

/-- Common sumcheck, point extension and machine shape computation. -/
theorem begin_level (reader : Reads r m g first) (valid : ShapeAt g mu lanes)
    (hv : (levels g)[i]? = some v) (fit : Fits v)
    (cur : At m first s point ds events) (hp : point.length = before i)
    (layer_ok : (layer v.folds).run events = some (rounds,post)) (claim : E) :
    let f := machine v.folds fit.1
    let rate := machine (v.depth - v.remaining) fit.2.1
    ∃ xs folded s₁ start s₂ n d row padded,
      r.sumcheck s claim 3#usize f = ok (.Ok (xs,folded),s₁) ∧
      m.point xs = rounds.map Round.t ∧ (m.point xs).length = v.folds ∧
      scalar folded = fold rounds (scalar claim) ∧
      r.extend s₁ xs = ok (start,s₂) ∧ start.val = (point ++ m.point xs).length ∧
      start.val = before (i+1) ∧ start.val + v.remaining = g.mu ∧
      At m first s₂ (point ++ m.point xs) ds post ∧
      Step mu lanes f rate start v n d row padded := by
  obtain ⟨_,length,total⟩ := WhirDimensions.dimensions valid hv
  let f := machine v.folds fit.1
  have hf : f.val = v.folds := rfl
  obtain ⟨xs,folded,s₁,run,hx,hxs,hf',one⟩ := reader.sumcheck s point ds events f
    rounds post claim cur (by omega) layer_ok
  obtain ⟨start,s₂,extend,st,two⟩ := reader.extend s₁ point ds post xs one (by omega)
  have hl : start.val = before (i+1) := by
    rw [st,List.length_append,hp,hxs,hf,length]
  obtain ⟨n,d,row,padded,dims⟩ := WhirDimensions.step valid hv fit start hl
  exact ⟨xs,folded,s₁,start,s₂,n,d,row,padded,run,hx,hxs,hf',extend,st,hl,by rw [hl,total],two,dims⟩

/-- An exact nonterminal result. In particular the root passed to merkle
    is the old one, the new root is retained, and the mixing draw is
    after the query positions. Both closures start after this fold. -/
theorem advance_one (reader : Reads r m g first) (ops : Equations r m g first basis)
    (valid : ShapeAt g mu lanes) (hv : (levels g)[i]? = some v) (fit : Fits v)
    (cur : At m first s point ds events) (hp : point.length = before i)
    (history : Tracks g.mu ds glue) (length : ds.length = 2*i)
    (claim : E) (root : D) (more : v.final = false)
    (layer_ok : (layer v.folds).run events = some (rounds,post)) (a : Advance)
    (reads : a.Reads v post rest) (bound : m.authorized (m.digest root) v a.q) :
    let after := point ++ rounds.map Round.t
    ∃ claim' root' t ds',
      checked.advance r s claim root mu lanes (v.folds == 6)
        (machine v.folds fit.1) (machine (v.depth - v.remaining) fit.2.1)
        (machine v.count fit.2.2) = ok (.Ok (claim',root'),t) ∧
      scalar claim' = raised a v (rounds.map Round.t) (fold rounds (scalar claim)) ∧
      m.digest root' = a.next ∧
      At m first t after ds' rest ∧ after.length = before (i+1) ∧
      Tracks g.mu ds' (added a v after.length :: glue) ∧ ds'.length = 2*(i+1) := by
  have mem := List.mem_of_getElem? hv
  obtain ⟨xs,f,s₁,start,s₂,n,d,row,pad,foldRun,hx,xlen,folded,ext,st,off,total,t₂,dims⟩ :=
    begin_level reader valid hv fit cur hp layer_ok claim
  rw [reads.root] at t₂
  obtain ⟨next,s₃,digest,hd,t₃⟩ := reader.digest _ _ _ _ _ t₂
  have remain : (point ++ m.point xs).length + n.val = g.mu := by
    rw [←st,dims.remain,total]
  obtain ⟨zs,s₄,samples,hz,hzn,t₄⟩ := reader.draws _ _ _ _ n a.z _ t₃ remain
    (by rw [dims.remain]; exact reads.samples)
  obtain ⟨ood,s₅,value,hy,t₅⟩ := reader.value _ _ _ _ _ t₄
  obtain ⟨s₆,grind,t₆⟩ := reader.grind _ _ _ _ _ t₅
  obtain ⟨qs,s₇,sampleQs,qi,t₇⟩ := reader.indices _ _ _ _ d (machine v.count fit.2.2)
    v a.q rest t₆ mem ⟨_,bound⟩ reads.query dims.depth_eq rfl
  simp only [Query.suffix,more,Bool.false_eq_true,ite_false] at t₇
  obtain ⟨t,s₈,sample,ht,t₈⟩ := reader.sample _ _ _ _ _ t₇
  obtain ⟨ws,powers,pow⟩ := ops.powers t qs a.q v mem reads.query.same ht qi
  obtain ⟨ys,s₉,openRows,ordered,t₉⟩ := reader.merkle _ _ _ v a.q rest root d row pad qs
    t₈ mem bound dims.depth_eq dims.row dims.leaf qi
  obtain ⟨b,batch,hb⟩ := ops.batch ys xs ws a.q v mem ordered xlen pow
  have room : ds.length + 1 < 12 := by
    have index := (List.getElem?_eq_some_iff.mp hv).choose
    simp [levels] at index
    have width := (ReaderLevel.query_bounds _ valid.range).1
    have hi := valid.range.2
    omega
  obtain ⟨u,s₁₀,push₁,hu,t₁₀⟩ := ops.pushOOD _ _ _ _ t start zs t₉ (by omega) st
    (by rw [hzn,remain])
  obtain ⟨w,s₁₁,push₂,hw,t₁₁⟩ := ops.pushQueries _ _ _ _ (times t t) start n qs ws a.q v t₁₀
    (by simpa using room) st remain mem dims.remain qi pow
  refine ⟨plus f (times t (plus ood (times t b))), next,s₁₁,
    ds ++ [(t,u),(times t t,w)], ?_,?_,hd,?_,?_,?_,?_⟩
  · simp only [checked.advance,foldRun,ext,dims.remove,dims.add,dims.sizes,digest,samples,
      value,QUERY_GRINDING_BITS,grind,sampleQs,sample,powers,openRows,batch,update r ops.field,
      push₁,push₂,bind_ok,uncurry_apply_pair]
  · simp only [plus_eq,times_scalar,folded,hy,hb,ht,hx,raised]
  · simpa only [List.append_assoc,List.cons_append,List.nil_append,hx] using t₁₁
  · rw [←hx,←st,off]
  · have add := append_pair g.mu ds glue history t u w _ _ hu hw
    rw [st,hx,hz,ht] at add
    exact add
  · simp only [List.length_append,List.length_cons,List.length_nil]
    omega

end Compact.Portable.WhirHost
