module
public import Reader.Types
public import Legacy.TapeSponge

@[expose] public section
namespace RustFullReader
open Aeneas Aeneas.Std Result FlatSpec HistoricalCompact.Portable

abbrev Slot := Array U64 4#usize
abbrev Block := Array U64 8#usize
abbrev Blocks := Array Block 3#usize
abbrev Key := Array U8 32#usize

def core.slice.Slice.last_chunk {T : Type _} (n : Usize) (x : Slice T) :
    Result (Option (Array T n)) :=
  if h : n.val ≤ x.val.length then
    ok (some (Array.from (x.val.drop (x.val.length-n.val)) (by simp; omega)))
  else ok none

def alloc.vec.Vec.clear {T : Type _} (_G : Type _) (_ : alloc.vec.Vec T) :
    Result (alloc.vec.Vec T) := ok (alloc.vec.Vec.from [] (by simp))

def ops.Builder.zero (_ : ops.Builder) : Result U64 := ok 0#u64

def stepLabel : Bytes := TapeSponge.label "FS/step"

def stepKey : Key :=
  Array.from ((stepLabel ++ List.replicate (32-stepLabel.length) 0).map (fun (x : UInt8) => (⟨x.toBitVec⟩ : U8)))
    (by
      have h : stepLabel.length ≤ 32 := by
        simp [stepLabel,TapeSponge.label]
        decide +kernel
      simp only [List.length_map,List.length_append,List.length_replicate]
      exact Nat.add_sub_of_le h)

theorem step_key_bytes : stepKey.val =
    ("Crosslink/v3/FS/step".toUTF8.toList ++ List.replicate 12 0).map
      (fun (x : UInt8) => (⟨x.toBitVec⟩ : U8)) := by
  have labelEq : "Crosslink/v3/" ++ "FS/step" = "Crosslink/v3/FS/step" := by
    apply String.toList_injective
    rw [String.toList_append]
    decide +kernel
  have len : ("Crosslink/v3/FS/step".toUTF8.toList : List UInt8).length = 20 := by
    simp only [String.toUTF8_eq_toByteArray,ByteArray.toList]
    decide +kernel
  simp only [stepKey,Array.from_val,stepLabel,TapeSponge.label,labelEq,len]

def ops.proof_hash.STEP : Result Key := ok stepKey

class BlockHash where
  keyed : Key → Slice Block → Result Block

def ops.hash.keyed [r : BlockHash] : Key → Slice Block → Result Block := r.keyed

def ops.hash.low (x : Block) : Result Slot :=
  ok (Array.from (x.val.take 4) (by simp))

end RustFullReader
