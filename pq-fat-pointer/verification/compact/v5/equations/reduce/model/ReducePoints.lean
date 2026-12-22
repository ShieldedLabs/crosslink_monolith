module
import all Init.Control.State
import all Init.Control.Option
public import ReduceShape
public import ReduceStart

/-! Individual points are uniformly bounded across the two packing
    operations. The application checks may reject. The only arithmetic
    hypotheses here are on dimensions of successful outputs. -/
@[expose] public section
namespace Compact.Portable.NativeExit.Layout
open Aeneas Aeneas.Std Result WP FlatSpec FlatProtocol FlatProtocol.Algebra
open RustReduceStack ScalarBridge alloc.vec
set_option maxHeartbeats 1600000
set_option maxRecDepth 2200

variable {g : Shape} {es rest : List Event}

theorem low_length (b : Bounds g) {α : Type} {xs : List α}
    (width : xs.length = 8 + g.logCalls) :
    (xs.take 6 ++ (xs.drop 8).take g.blockLog).length = 6 + g.blockLog := by
  have := b.pivot
  rw [List.length_append,List.length_take,List.length_take,List.length_drop,width]
  omega

theorem packed_bounds (b : Bounds g) {m n : Nat}
    (first : m = 6 + g.blockLog) (last : n = g.highLog) :
    m + n = g.mu ∧ m + n ≤ Usize.max ∧ n < System.Platform.numBits := by
  have cap : 30 ≤ Usize.max := by scalar_tac
  have bits : 32 ≤ System.Platform.numBits := by cases System.Platform.numBits_eq <;> omega
  have := b.width
  have := b.mu.2
  have := b.high
  omega

/-- The exact list equations in coefficients_exact and verify.complete yield
    both the allocation premise and the packed width. No value injectivity is
    required for either dimension. -/
theorem packed {α β γ δ : Type} (b : Bounds g) {low tail : List α} {q : List β} {p : List γ}
    {value : α → δ} {read : γ → δ} {write : α → β} {block : Usize}
    (width : p.length = 8 + g.logCalls) (blockEq : block.val = g.blockLog)
    (base : low.map value = (p.map read).take 6 ++ ((p.map read).drop 8).take block.val)
    (top : tail.length = g.highLog) :
    low.length = 6 + g.blockLog ∧ low.length + tail.length ≤ Usize.max ∧
    (q = (low ++ tail).map write → q.length = g.mu) := by
  have first : low.length = 6 + g.blockLog := by
    rw [← List.length_map (f := value),base,blockEq]
    exact low_length b (by rw [List.length_map,width])
  have result := packed_bounds b first top
  exact ⟨first,result.2.1,fun eq => by rw [eq,List.length_map,List.length_append,result.1]⟩

theorem pack_length (b : Bounds g) {p slices q ys : Point}
    (width : p.length = 8 + g.logCalls)
    (run : (pack g p slices).run es = some ((q,ys),rest)) :
    q.length = g.mu ∧ ys.length = 64 := by
  unfold pack at run
  obtain ⟨_,_,_,run⟩ := WhirFlow.unbind run
  obtain ⟨rs,_,rounds,run⟩ := WhirFlow.unbind run
  obtain ⟨_,_,values,run⟩ := WhirFlow.unbind run
  obtain ⟨_,_,_,run⟩ := WhirFlow.unbind run
  simp only [StateT.run_pure] at run
  obtain ⟨⟨rfl,rfl⟩,_⟩ := run
  refine ⟨?_,(WhirFlow.sequence _ _ WhirFlow.value_read values).1⟩
  rw [List.length_append,low_length b width,List.length_map,(WhirFlow.layers rounds).1,b.width]

theorem indexed (b : Bounds g) {base values : Point}
    (width : base.length = 6 + g.blockLog) (count : values.length = g.groups) :
    let xs := values.zipIdx.map fun (v,i) => (base ++ bits g.highLog i,v)
    xs.length = g.groups ∧ ∀ x ∈ xs, x.1.length = g.mu := by
  refine ⟨by simp [count],?_⟩
  intro x hx
  obtain ⟨⟨v,i⟩,_,rfl⟩ := List.mem_map.mp hx
  simp [bits,width,b.width]

theorem link_dimensions (b : Bounds g) {tables : Tables} {s : Statement}
    {r : Roster s} {hints : Bytes} {claims : List (Point × Scalar)}
    (run : (link tables g s r hints).run es = some (claims,rest)) :
    claims.length = g.groups ∧ ∀ x ∈ claims, x.1.length = g.mu := by
  unfold link at run
  obtain ⟨_,_,_,run⟩ := WhirFlow.unbind run
  obtain ⟨_,_,_,run⟩ := WhirFlow.unbind run
  obtain ⟨rs,_,rounds,run⟩ := WhirFlow.unbind run
  obtain ⟨⟨_,_⟩,_,_,run⟩ := WhirFlow.unbind run
  obtain ⟨_,_,_,run⟩ := WhirFlow.unbind run
  obtain ⟨_,_,_,run⟩ := WhirFlow.unbind run
  obtain ⟨q,_,random,run⟩ := WhirFlow.unbind run
  obtain ⟨values,_,read,run⟩ := WhirFlow.unbind run
  obtain ⟨_,_,_,run⟩ := WhirFlow.unbind run
  simp only [StateT.run_pure] at run
  obtain ⟨rfl,_⟩ := run
  apply indexed b _ (WhirFlow.sequence _ _ WhirFlow.value_read read).1
  rw [List.length_append,List.length_append,List.length_take,List.length_reverse,List.length_map,
    (WhirFlow.layers rounds).1,(WhirFlow.sequence _ _ WhirFlow.challenge_read random).1,
    Nat.min_eq_left b.pivot]
  rfl

/-- The original claim vector is neither sorted nor deduplicated. The
    out-of-domain pair occupies the last slot of the actual Vec. -/
theorem append_ood (b : Bounds g) (claims : Vec Claim) (z : Vec E) (ood : E)
    (size : z.val.length = g.mu)
    (dims : (claimsView claims.val).length = g.groups ∧
      ∀ x ∈ claimsView claims.val, x.1.length = g.mu) :
    claims.push (z,ood) ⦃ out =>
      out.val = claims.val ++ [(z,ood)] ∧
      claimsView out.val = claimsView claims.val ++ [(pointView z,scalar ood)] ∧
      (∀ x ∈ out.val, x.1.val.length = g.mu) ⦄ := by
  have n : claims.val.length = g.groups := by simpa [claimsView] using dims.1
  have room : claims.val.length < Usize.max := by
    have := b.groups.2
    have cap : 17 ≤ Usize.max := by scalar_tac
    omega
  apply spec_mono (Vec.push_spec claims (z,ood) room)
  intro out h
  refine ⟨h,by simp [h,claimsView],?_⟩
  intro x hx
  rw [h,List.mem_append,List.mem_singleton] at hx
  rcases hx with hx|rfl
  · have m := dims.2 (pointView x.1,scalar x.2) (List.mem_map_of_mem hx)
    simpa [pointView] using m
  · exact size

end Compact.Portable.NativeExit.Layout
