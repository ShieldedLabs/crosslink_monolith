module
public import ReaderLevel
public import RustWhirConfig.Funs

/-!
V5 rate-one agreement for the upstream WHIR table and loop. The table
initializer and the lookup body are translated separately. The reviewed
closure conversion supplies the unchanged shared table to the latter.
Configuration extraction links that lookup at the generated external
function boundary. See the pinned source slices and checks in whir_config.py.
The supported range excludes two lower sizes accepted by upstream.
-/

@[expose] public section
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP
namespace Compact.Portable.ReaderWhirConfig
open FlatProtocol
open RustWhirConfig.whir
set_option maxHeartbeats 1400000
set_option maxRecDepth 2000

/-- Read all words in the returned shared slice, including repetitions. -/
def values (q : Slice Usize) : List Nat := q.val.map (fun x => x.val)

/-- Read the entire extracted rate-one row, using the upstream log offset. -/
def entry (m : Nat) : Option (Slice Usize) :=
  RustWhirTable.whir.WHIR_QUERIES.val[0]?.bind fun row => row.val[m - 16]?

theorem table (m : Nat) (range : 18 ≤ m ∧ m ≤ 30) :
    (entry m).map values = some (queries m) := by
  have all : ∀ i : Fin 31, 18 ≤ i.val →
      (entry i.val).map values = some (queries i.val) := by decide +kernel
  exact all ⟨m, by omega⟩ range.1

private theorem subtract (x y : Usize) (h : y.val ≤ x.val) :
    ∃ z, Usize.checked_sub x y = some z ∧ z.val = x.val - y.val := by
  have hs := Usize.checked_sub_bv_spec x y
  cases he : Usize.checked_sub x y with
  | none => rw [he] at hs; simp at hs; omega
  | some z =>
    rw [he] at hs
    exact ⟨z,rfl,hs.2.1⟩

private theorem array_get {T : Type} {n : Usize} (v : Std.Array T n) (i : Usize) :
    core.slice.Slice.get (core.slice.index.SliceIndexUsizeSlice T) (Array.to_slice v) i =
      ok v.val[i.val]? := by
  simp only [core.slice.Slice.get,
    core.slice.index.Usize.get,Slice.getElem?_Usize_eq,Array.to_slice,Slice.from_val]

private theorem copy_slice (q : Option (Slice Usize)) :
    RustWhirLookup.core.option.OptionShared0T.copied
      (RustWhirLookup.Shared0T.Insts.CoreMarkerCopy (Slice Usize)) q = ok q := by
  cases q <;> rfl

theorem lookup_value (mu : Usize) (range : 18 ≤ mu.val ∧ mu.val ≤ 30) :
    whir_queries mu 1#usize = ok (entry mu.val) := by
  obtain ⟨i,h1,hi⟩ := subtract 1#usize 1#usize (Nat.le_refl _)
  have hz : i = 0#usize := UScalar.eq_of_val_eq (by scalar_tac)
  subst i
  obtain ⟨j,h2,hj⟩ := subtract mu 16#usize (by scalar_tac)
  unfold whir_queries RustWhirLookup.whir.whir_queries
  simp only [RustWhirLookup.whir.MIN_LOG_INV_RATE,RustWhirLookup.layout.MIN_STACKED_LOG,
    h1,h2,lift,bind_ok,RustWhirLookup.core.option.Option.Insts.CoreOpsTry_traitTry.branch]
  have first := table mu.val range
  cases hrow : RustWhirTable.whir.WHIR_QUERIES.val[0]? with
  | none => rw [entry,hrow] at first; contradiction
  | some row =>
    change j.val = mu.val - 16 at hj
    simp only [array_get, show (0#usize).val = 0 from rfl, hrow, bind_ok, copy_slice, hj,
      entry, Option.bind_some]

theorem lookup (mu : Usize) (range : 18 ≤ mu.val ∧ mu.val ≤ 30) :
    whir_queries mu 1#usize ⦃ out => out.map values = some (queries mu.val) ⦄ := by
  rw [lookup_value mu range, spec_ok]
  exact table mu.val range

open Aeneas.Std.alloc.vec

/-- The widths and rates implied by the independent level schedule. -/
def fold (i : Nat) : Nat := if i = 0 then 6 else 4
def rate (i : Nat) : Nat := 1 + 3 * i
def words (v : Vec Usize) : List Nat := v.val.map (fun x => x.val)
def tracks (v : Vec Usize) (f : Nat → Nat) (size : Nat) : Prop :=
  words v = (List.range size).map f

theorem tracks.size {v : Vec Usize} {f : Nat → Nat} {i : Nat}
    (h : tracks v f i) : v.val.length = i := by
  have hl := congrArg List.length h
  simpa only [words,List.length_map,List.length_range] using hl

private theorem previous (v : Vec Usize) (f : Nat → Nat) (i : Nat)
    (seq : tracks v f i) (p : Usize) (hp : p.val + 1 = i) :
    Vec.index (core.slice.index.SliceIndexUsizeSlice Usize) v p ⦃ x =>
      x.val = f (i-1) ⦄ := by
  have high : p.val < i := by omega
  have pin : p.val < v.val.length := by rw [seq.size]; exact high
  rw [Vec.index_slice_index]
  apply spec_mono (Vec.index_usize_spec v p pin)
  intro x hx
  have pick := congrArg (fun l : List Nat => l[p.val]?) seq
  simp only [words,List.getElem?_map,List.getElem?_range high,
    List.getElem?_eq_getElem pin,Option.map_some,Option.some.injEq] at pick
  rw [hx, show i - 1 = p.val by omega]
  exact pick

private theorem append (v : Vec Usize) (f : Nat → Nat) (i : Nat)
    (seq : tracks v f i) (cap : i ≤ 6) (x : Usize) (hx : x.val = f i) :
    Vec.push v x ⦃ w => tracks w f (i+1) ⦄ := by
  apply spec_mono (Vec.push_spec v x (by rw [seq.size]; scalar_tac))
  intro w hw
  unfold tracks words at *
  simp only [hw,List.map_append,seq,List.range_succ,List.map_cons,List.map_nil,hx]

private theorem reduction (v : Vec Usize) (i : Nat) (seq : tracks v fold i) :
    (if Vec.len v = 1#usize then ok RS_DOMAIN_INITIAL_REDUCTION_FACTOR
     else ok RS_DOMAIN_SUBSEQUENT_REDUCTION_FACTOR) ⦃ x =>
       x.val = if i = 1 then 3 else 1 ⦄ := by
  have len : (Vec.len v).val = i := seq.size
  split
  · have one : i = 1 := by scalar_tac
    rw [spec_ok, ite_eq_left one, RS_DOMAIN_INITIAL_REDUCTION_FACTOR]
    rfl
  · have more : i ≠ 1 := by scalar_tac
    rw [spec_ok, ite_eq_right more, RS_DOMAIN_SUBSEQUENT_REDUCTION_FACTOR]
    rfl

/-- Exact loop invariant for a nonempty prefix of the two vectors. -/
theorem ladder (m : Nat) (range : 18 ≤ m ∧ m ≤ 30) (i : Nat)
    (lo : 1 ≤ i) (hi : i ≤ (queries m).length) (folds rates : Vec Usize)
    (hf : tracks folds fold i) (hr : tracks rates rate i)
    (remaining : Usize) (left : remaining.val = m - (6 + 4 * (i-1))) :
    derive_config_loop folds rates remaining ⦃ out =>
      tracks out.1 fold (queries m).length ∧ tracks out.2 rate (queries m).length ⦄ := by
  have len := (ReaderLevel.query_bounds m range).1
  have useF : (Vec.len folds).val = i := hf.size
  have useR : (Vec.len rates).val = i := hr.size
  rw [derive_config_loop,RESIDUAL_MAX_LOG]
  split
  · have more : 5 < remaining.val := by scalar_tac
    have room : i < (queries m).length := by omega
    apply spec_bind (reduction folds i hf)
    intro red hred
    step as ⟨rp,hp⟩
    apply spec_bind (previous rates rate i hr rp (by scalar_tac))
    intro oldRate hrate
    step as ⟨fp,hq⟩
    apply spec_bind (previous folds fold i hf fp (by scalar_tac))
    intro oldFold hfold
    have sum : oldRate.val + oldFold.val = red.val + rate i := by
      unfold fold at hfold
      unfold rate at hrate ⊢
      split at hred <;> split at hfold <;> omega
    have cap : rate i ≤ 19 := by unfold rate; omega
    have redCap : red.val ≤ 3 := by rw [hred]; split <;> decide
    have wordCap : 22 ≤ Usize.max := by scalar_tac
    apply spec_bind (Usize.add_spec (x := oldRate) (y := oldFold) (by omega))
    intro total ht
    apply spec_bind (Usize.sub_spec (x := total) (y := red) (by omega))
    intro newRate hn
    apply spec_bind (append rates rate i hr (by omega) newRate (by omega))
    intro rates' hr'
    simp only [lift,bind_ok,SUBSEQUENT_FOLDING_FACTOR]
    let f := core.cmp.impls.OrdUsize.min 4#usize remaining
    have fv : f.val = 4 := by
      unfold f
      rw [core.cmp.impls.OrdUsize.min_val, Nat.min_eq_left (by scalar_tac)]
      rfl
    apply spec_bind (Usize.sub_spec (x := remaining) (y := f) (by omega))
    intro rest hrest
    apply spec_bind (append folds fold i hf (by omega) f (by rw [fold,ite_eq_right (by omega),fv]))
    intro folds' hf'
    exact ladder m range (i+1) (by omega) room folds' rates' hf' hr' rest (by omega)
  · have last : remaining.val ≤ 5 := by scalar_tac
    have finished : (queries m).length = i := by omega
    rw [spec_ok,finished]
    exact ⟨hf,hr⟩
termination_by (queries m).length - i
decreasing_by omega

def agrees (m : Nat) (c : WhirConfig) : Prop :=
  values c.queries = queries m ∧
  tracks c.folds fold (queries m).length ∧
  tracks c.log_inv_rates rate (queries m).length

/-- The translated implementation returns both vectors and the exact slice
    and passes its length check for every supported rate-one profile. -/
theorem derive (mu : Usize) (range : 18 ≤ mu.val ∧ mu.val ≤ 30) :
    derive_config mu 1#usize ⦃ out =>
      ∃ c, out = core.result.Result.Ok c ∧ agrees mu.val c ⦄ := by
  have len := (ReaderLevel.query_bounds mu.val range).1
  unfold derive_config
  apply spec_bind (lookup mu range)
  intro raw hraw
  obtain ⟨q,rfl,hq⟩ := Option.map_eq_some_iff.mp hraw
  simp only [core.option.Option.ok_or_some,bind_ok,core.result.Result.Insts.CoreOpsTry.branch,
    lift, INITIAL_FOLDING_FACTOR]
  apply spec_bind (Usize.sub_spec (x := mu) (y := 6#usize) (by scalar_tac))
  intro rem hrem
  let fs := alloc.slice.Slice.into_vec (Array.to_slice (Array.make 1#usize [6#usize]))
  let rs := alloc.slice.Slice.into_vec (Array.to_slice (Array.make 1#usize [1#usize]))
  apply spec_bind (ladder mu.val range 1 (by decide) (by omega) fs rs rfl rfl rem (by scalar_tac))
  rintro ⟨folds,rates⟩ ⟨hf,hr⟩
  have size : q.val.length = (queries mu.val).length := by
    simpa only [values,List.length_map] using congrArg List.length hq
  have same : Slice.len q = Vec.len folds := by
    apply UScalar.eq_of_val_eq
    change q.val.length = folds.val.length
    exact size.trans hf.size.symm
  have passed : RustWhirConfig.require (Slice.len q = Vec.len folds)
      RustWhirConfig.VerifierError.QueryCountLadder = ok (core.result.Result.Ok ()) := by
    rw [same]
    simp [RustWhirConfig.require]
  have check : RustWhirConfig.require (Slice.len q = Vec.len folds)
      RustWhirConfig.VerifierError.QueryCountLadder ⦃ out => out = core.result.Result.Ok () ⦄ := by
    rw [passed,spec_ok]
  apply spec_bind check
  rintro x rfl
  simp only [bind_ok,spec_ok]
  exact ⟨_,rfl,hq,hf,hr⟩

/-- Each indexed level has its own count, folding width and domain depth.
    No truncating zip is used. Both vector lengths equal the table length. -/
theorem agrees.indexed {g : Shape} {c : WhirConfig} (h : agrees g.mu c)
    (i : Nat) (v : Level) (level : (levels g)[i]? = some v) :
    (values c.queries)[i]? = some v.count ∧
    (words c.folds)[i]? = some v.folds ∧
    (words c.log_inv_rates)[i]?.map (v.remaining + ·) = some v.depth := by
  obtain ⟨hq,hf,hr⟩ := h
  unfold tracks at hf hr
  simp only [levels,List.getElem?_map,List.getElem?_zipIdx] at level
  cases hget : (queries g.mu)[i]? with
  | none => simp [hget] at level
  | some q =>
    obtain ⟨hi,_⟩ := List.getElem?_eq_some_iff.mp hget
    simp only [hget,Option.map_some,Nat.zero_add,Option.some.injEq] at level
    subst v
    simp only [hq,hf,hr,hget,List.getElem?_map,List.getElem?_range hi,Option.map_some]
    exact ⟨trivial,rfl,rfl⟩

theorem derive_signer (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024)
    (mu : Usize) (hm : mu.val = (shape k).mu) :
    derive_config mu 1#usize ⦃ out => ∃ c, out = core.result.Result.Ok c ∧
      agrees (shape k).mu c ∧
      ∀ (i : Nat) (v : Level), (levels (shape k))[i]? = some v →
        (values c.queries)[i]? = some v.count ∧
        (words c.folds)[i]? = some v.folds ∧
        (words c.log_inv_rates)[i]?.map (v.remaining + ·) = some v.depth ⦄ := by
  have range := (ReaderLevel.signer_bounds k lo hi).1
  apply spec_mono (derive mu (by rw [hm]; exact range))
  rintro out ⟨c,eq,h⟩
  rw [hm] at h
  exact ⟨c,eq,h,h.indexed⟩

/-- Composition for the actual reader loop. Its input count comes from
    the returned slice at this index. Its length is the native slice length. -/
theorem schedule_signer (k : Nat) (lo : 1 ≤ k) (hi : k ≤ 1024)
    (mu lanes : Usize) (hm : mu.val = (shape k).mu) (hw : lanes.val = (shape k).lanes) :
    whir_queries mu 1#usize ⦃ out => ∃ q, out = some q ∧ values q = queries (shape k).mu ∧
      ∀ i count : Usize, q.val[i.val]? = some count →
        RustLevel.schedule mu lanes i (Slice.len q) count ⦃ raw =>
          ∃ v, (levels (shape k))[i.val]? = some v ∧
            raw.map (ReaderLevel.unpack count.val) = some (v, if i.val = 0 then 64 else 48) ⦄ ⦄ := by
  have range := (ReaderLevel.signer_bounds k lo hi).1
  apply spec_mono (lookup mu (by rw [hm]; exact range))
  intro out h
  rw [hm] at h
  obtain ⟨q,rfl,hq⟩ := Option.map_eq_some_iff.mp h
  refine ⟨q,rfl,hq,?_⟩
  intro i count atI
  apply ReaderLevel.schedule_signer mu lanes i (Slice.len q) count k lo hi hm hw
  · change q.val.length = _
    simpa only [values,List.length_map] using congrArg List.length hq
  · rw [← hq,values,List.getElem?_map,atI,Option.map_some]

end Compact.Portable.ReaderWhirConfig
