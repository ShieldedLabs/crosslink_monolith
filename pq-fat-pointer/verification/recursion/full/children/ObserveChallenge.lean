module
public import ObserveCore

@[expose] public section
namespace RustFullObserve
open Aeneas Aeneas.Std Result WP
open RustFullQuorum (found)
open Compact.Full.Quorum (word)

def atWord {n : Usize} (v : Array U64 n) (i : Fin n.val) : U64 :=
  v.val[i.val]'(by have := v.property; omega)

theorem atWord_exact {n : Usize} (v : Array U64 n) (i : Usize) (inside : i.val < n.val) :
    v.index_usize i = ok (atWord v ⟨i.val,inside⟩) := by
  obtain ⟨x,run,eq⟩ := found (Array.index_usize_spec v i (by scalar_tac))
  exact run.trans (congrArg Result.ok eq)

def squeezeValues (out : H) : Triple × U64 :=
  let a := atWord out ⟨0,by decide⟩
  let b := atWord out ⟨1,by decide⟩
  let c := atWord out ⟨2,by decide⟩
  let d := atWord out ⟨3,by decide⟩
  (Array.make 3#usize [a ^^^ d,b ^^^ d,c],d)

theorem squeeze_challenge_exact [RustFullReader.BlockHash] (r : Reader) :
    r.squeeze_challenge = (do
      let (raw,after) ← r.squeeze
      ok (squeezeValues raw,after)) := by
  unfold Reader.squeeze_challenge
  congr 1
  funext p
  rcases p with ⟨raw,after⟩
  simp only [uncurry_apply_pair,atWord_exact raw 0#usize (by decide),
    atWord_exact raw 1#usize (by decide),atWord_exact raw 2#usize (by decide),
    atWord_exact raw 3#usize (by decide),bind_ok,ops.xor,squeezeValues]
  rfl

theorem challenge_exact [RustFullReader.BlockHash] (r : Reader) :
    r.challenge =
      (match r.ground with
      | some sample => ok (sample,{r with ground := none})
      | none => do
        let ((sample,_),after) ← r.squeeze_challenge
        ok (sample,after)) := by
  unfold Reader.challenge
  cases r
  rename_i b raw pos valid cv pending ground bound
  cases ground <;> rfl

theorem digest_exact [RustFullReader.BlockHash] (r : Reader) :
    r.digest = (do
      let total ← r.bound + 32#usize
      let (left,next) ← ({r with bound := total} : Reader).observe 2#usize 1#u64
      let (right,after) ← next.observe 2#usize 1#u64
      let a := atWord left ⟨0,by decide⟩
      let b := atWord left ⟨1,by decide⟩
      let c := atWord right ⟨0,by decide⟩
      let d := atWord right ⟨1,by decide⟩
      ok (Array.make 4#usize [a,b,c,d],after)) := by
  unfold Reader.digest
  congr 1
  funext n
  congr 1
  funext p
  rcases p with ⟨x,next⟩
  simp only [uncurry_apply_pair,atWord_exact x 0#usize (by decide),
    atWord_exact x 1#usize (by decide),bind_ok]
  congr 1
  funext p
  rcases p with ⟨y,after⟩
  simp only [uncurry_apply_pair,atWord_exact y 0#usize (by decide),
    atWord_exact y 1#usize (by decide),bind_ok]
  rfl

def limbs (d : U64) : Bits :=
  Array.from ((RustFullQuorum.parts 64 d.val).map (UScalar.cast_fromBool .U64))
    (by simp [RustFullQuorum.parts])

def prefixBits (d : U64) : List Bool := (RustFullQuorum.parts 64 d.val).take 17

theorem packed_prefix (d : U64) (b : ops.Builder) :
    (do
      let bs ← ops.bits64 d
      let count ← ops.verifier.QUERY_GRINDING_BITS
      let size ← lift (UScalar.cast .Usize count)
      let s ← core.array.Array.index
        (core.ops.index.IndexSlice (core.slice.index.SliceIndexRangeToUsizeSlice U64))
        bs ⟨size⟩
      let p ← ops.Builder.pack b s
      ops.is_zero p) =
    (if d.val % 131072 = 0 then ok () else fail .panic) := by
  have load : ops.bits64 d = ok (limbs d) := rfl
  have cast : UScalar.cast .Usize 17#u32 = 17#usize := by scalar_tac
  let take : core.ops.range.RangeTo Usize := ⟨17#usize⟩
  have fits : take.end ≤ (limbs d).to_slice.length := by scalar_tac
  obtain ⟨s,run,vals,_⟩ := found
    (core.slice.index.SliceIndexRangeToUsizeSlice.index.step_spec take (limbs d).to_slice fits)
  have read : core.slice.index.SliceIndexRangeToUsizeSlice.index ⟨17#usize⟩
      (limbs d).to_slice = ok s := run
  have words : s.val = (prefixBits d).map (UScalar.cast_fromBool .U64) := by
    rw [vals,Array.val_to_slice,limbs,Array.from_val]
    simp [prefixBits,List.slice,take]
  have num : ∀ c : Bool, (UScalar.cast_fromBool .U64 c).val ≤ 1 := by
    intro c
    rw [UScalar.cast_fromBool_val_eq]
    cases c <;> decide
  have binary : s.val.length ≤ 64 ∧ ∀ w ∈ s.val, w.val ≤ 1 := by
    rw [words]
    constructor
    · simp [prefixBits,RustFullQuorum.parts]
    · intro w mem
      obtain ⟨c,_,rfl⟩ := List.mem_map.mp mem
      exact num c
  have map : s.val.map (fun w => w.val != 0) = prefixBits d := by
    rw [words,List.map_map]
    have decode : (fun c => ((UScalar.cast_fromBool .U64 c).val != 0)) = id := by
      funext c
      cases c <;> rfl
    rw [show (fun w : U64 => w.val != 0) ∘ UScalar.cast_fromBool .U64 =
        (fun c => ((UScalar.cast_fromBool .U64 c).val != 0)) from rfl,decode,List.map_id]
  have packedLt : word (prefixBits d) < 2^64 := by
    have h := Compact.Full.Quorum.word_bound (prefixBits d)
    have len : (prefixBits d).length ≤ 64 := by simp [prefixBits,RustFullQuorum.parts]
    exact h.trans_le (Nat.pow_le_pow_right (by decide) len)
  have masked : word (prefixBits d) = d.val % 131072 := by
    unfold prefixBits
    have pt : (RustFullQuorum.parts 64 d.val).take 17 = RustFullQuorum.parts 17 d.val := by
      simp only [RustFullQuorum.parts,← List.map_take,List.take_range]
      rfl
    rw [pt,RustFullQuorum.bit_parts]
    rfl
  simp only [load,bind_ok,ops.verifier.QUERY_GRINDING_BITS,cast,lift,
    Array.index_SliceIndexRangeToUsizeSlice,read,ops.Builder.pack,ite_eq_left binary,map,ops.is_zero]
  have z : ((⟨BitVec.ofNat 64 (word (prefixBits d))⟩ : U64) = 0#u64) ↔
      d.val % 131072 = 0 := by
    rw [UScalar.eq_equiv]
    change (BitVec.ofNat 64 (word (prefixBits d))).toNat = 0 ↔ _
    rw [BitVec.toNat_ofNat,Nat.mod_eq_of_lt packedLt,masked]
  simp only [z]

theorem grind_exact [RustFullReader.BlockHash] (r : Reader) :
    r.grind = (do
      let total ← r.bound + 24#usize
      let (_,next) ← ({r with bound := total} : Reader).observe 1#usize 4#u64
      let ((sample,d),after) ← next.squeeze_challenge
      if d.val % 131072 = 0 then
        ok {after with ground := some sample}
      else fail .panic) := by
  unfold Reader.grind
  apply congrArg (Std.bind (r.bound + 24#usize))
  funext total
  apply congrArg (Std.bind (({r with bound := total} : Reader).observe 1#usize 4#u64))
  funext observed
  rcases observed with ⟨_,next⟩
  apply congrArg (Std.bind next.squeeze_challenge)
  funext drawn
  rcases drawn with ⟨⟨sample,d⟩,after⟩
  let done := {after with ground := some sample}
  have run := congrArg (fun c => Std.bind c (fun _ => ok done)) (packed_prefix d after.b)
  simp only [Std.bind_assoc] at run
  apply run.trans
  by_cases tests : d.val % 131072 = 0 <;> simp [tests,done]

end RustFullObserve
