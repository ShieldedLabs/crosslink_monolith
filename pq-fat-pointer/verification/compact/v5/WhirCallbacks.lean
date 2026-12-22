module
public import WhirAdapter

/-! All reader obligations on the fixed profile, including every
    transcript effect and the order of the accumulated fold point. -/
@[expose] public section
namespace Compact.Portable.WhirFlow
open Aeneas Aeneas.Std Result WP RustPilot alloc.vec ScalarBridge RustNonce
open FlatSpec FlatProtocol FlatProtocol.Algebra WhirReads WhirHost WhirBatch WhirDispatch
set_option maxHeartbeats 1900000
set_option maxRecDepth 2300

variable {X : Type} {s : Session X} {p : Input} {held : Held X}
  {pt : Point} {ds : List WhirArithmetic.Pending} {es rest : List Event}

theorem changed (h : At (image p held) p.first s pt ds es)
    {u : ReaderNonce.T} (pending : Progress p u rest) :
    At (image p held) p.first (s.update u) pt ds rest :=
  ⟨⟨h.ready.1,h.ready.2.1,pending⟩,pending.seen⟩

theorem collect_ok (xs : List E) (size : xs.length ≤ Usize.max) :
    ∃ zs, collect xs = ok zs ∧ zs.val = xs :=
  ⟨Vec.from xs size,by simp [collect,size],Vec.from_val _ _⟩

theorem sumcheck (h : At (image p held) p.first s pt ds es)
    {n : Usize} {rs : List Round} (claim : E)
    (spec : (layer n.val).run es = some (rs,rest)) :
    ∃ xs f t, loop s claim 3#usize n = ok (.Ok (xs,f),t) ∧
      point xs = rs.map Round.t ∧ (point xs).length = n.val ∧
      scalar f = fold rs (scalar claim) ∧ At (image p held) p.first t pt ds rest := by
  obtain ⟨len,rfl⟩ := layers spec
  obtain ⟨xs,y,u,run,xsEq,foldEq,next⟩ :=
    repeated_ok s.tape claim rs p rest h.ready.2.2
  have size : xs.length = n.val := by rw [←List.length_map (f := scalar),xsEq,List.length_map,len]
  obtain ⟨zs,packed,words⟩ := collect_ok xs (by rw [size]; scalar_tac)
  rw [len] at run
  have samples : point zs = rs.map Round.t := by rw [point,words,xsEq]
  refine ⟨zs,y,s.update u,?_,samples,by simp [samples,len],foldEq,changed h next⟩
  simp only [loop,ite_true,run,packed,bind_ok,uncurry_apply_pair]

theorem extend_ok (h : At (image p held) p.first s pt ds es) (xs : VectorE)
    (size : pt.length + (point xs).length ≤ 30) :
    ∃ start t, extend s xs = ok (start,t) ∧ start.val = (pt ++ point xs).length ∧
      At (image p held) p.first t (pt ++ point xs) ds es := by
  have folds : point s.folds = pt := h.ready.1
  have fits : (s.folds.val ++ xs.val).length ≤ Usize.max := by
    rw [←folds] at size
    simp [point] at size
    rw [List.length_append]
    exact size.trans (by scalar_tac)
  obtain ⟨zs,packed,words⟩ := collect_ok _ fits
  have same : point zs = pt ++ point xs := by rw [←folds,point,words,List.map_append]; rfl
  refine ⟨zs.len,{s with folds := zs},?_,?_,⟨same,h.ready.2⟩,h.seen⟩
  · simp [extend,packed]
  · rw [←same,point,List.length_map]
    rfl


theorem reads (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024)
    (p : Input) (held : Held X) (r : Reader X) :
    WhirHost.Reads (driver p held r) (image p held) (shape k) p.first := by
  have small := (ReaderLevel.signer_bounds k lo hi).1.2
  constructor
  · intro s pt ds es n rs rest claim h _ spec
    exact sumcheck h claim spec
  · intro s pt ds es xs h size
    exact extend_ok h xs (size.trans small)
  · intro s pt ds d rest h
    obtain ⟨root,u,call,eq,after⟩ := digest h.ready.2.2
    refine ⟨root,s.update u,?_,by simpa only [image,bytes,rootBytes,Array.val_to_slice] using eq,changed h after⟩
    simp only [driver,WhirFold.driver,WhirBatch.native,read,reply,call,bind_ok,uncurry_apply_pair,id]
  · intro s pt ds es n zs rest h _ spec
    obtain ⟨xs,u,call,same,len,after⟩ := samples h.ready.2.2 spec
    refine ⟨vector xs,s.update u,?_,same,len,changed h after⟩
    simp only [driver,WhirFold.driver,WhirBatch.native,read,call,bind_ok,uncurry_apply_pair]
  · intro s pt ds x rest h
    obtain ⟨y,u,call,same,after⟩ := value h.ready.2.2
    refine ⟨element y,s.update u,?_,(agreement y).trans same,changed h after⟩
    simp only [driver,WhirFold.driver,WhirBatch.native,read,reply,call,bind_ok,uncurry_apply_pair]
  · intro s pt ds es n xs rest h _ spec
    obtain ⟨ys,u,call,same,len,after⟩ := scalars h.ready.2.2 spec
    refine ⟨vector ys,s.update u,?_,same,len,changed h after⟩
    simp only [driver,WhirFold.driver,WhirBatch.native,read,reply,call,bind_ok,uncurry_apply_pair]
  · intro s pt ds x rest h
    obtain ⟨u,call,after⟩ := nonce h.ready.2.2
    refine ⟨s.update u,?_,changed h after⟩
    simp only [driver,WhirFold.driver,WhirBatch.native,read,reply,call,bind_ok,uncurry_apply_pair,id]
  · intro s pt ds es depth count v q rest h member bound spec hd hc
    obtain ⟨qs,u,call,same,after⟩ :=
      positions _ small v member q h.ready.2.2 spec bound depth count hd hc
    refine ⟨qs,s.update u,?_,same,changed h after⟩
    simp only [driver,WhirFold.driver,WhirBatch.native,read,call,bind_ok,uncurry_apply_pair]
  · intro s pt ds x rest h
    obtain ⟨y,u,call,same,after⟩ := sample h.ready.2.2
    refine ⟨element y,s.update u,?_,(agreement y).trans same,changed h after⟩
    simp only [driver,WhirFold.driver,WhirBatch.native,read,call,bind_ok,uncurry_apply_pair]
  · intro s pt ds v q rest root depth words leaf qs h member bound hd hw hl source
    obtain ⟨rs,u,call,agree,after⟩ :=
      merkle k lo hi v member root q h.ready.2.2 bound depth words leaf hd hw hl qs source
    refine ⟨rs,s.update u,?_,agree,changed h after⟩
    simp only [driver,WhirFold.driver,WhirBatch.native,read,reply,call,bind_ok,uncurry_apply_pair]

end Compact.Portable.WhirFlow
