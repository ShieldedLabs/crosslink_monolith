import CompactAgreement
import TapeDigest

open Compact.Portable RustPilot FlatSpec
open TapeCursor

def main (args : List String) : IO Unit := do
  let [dst] := args | throw (IO.userError "output path required")
  let mut output : Array UInt8 := #[]
  let mut count : Nat := 0
  for len in [0, 1, 7, 8, 9, 15, 16, 23, 24, 25, 31, 32, 33, 383, 384, 385,
              431, 432, 433, 511, 512, 513, 1024, 1025] do
    let input := (List.range len).map fun i => UInt8.ofNat (i * 113 + 5)
    if h : input.length ≤ Aeneas.Std.Usize.max then
      let p := packedSlice input h
      for mode in [0, 1, 2, 3] do
        let data := input.zipIdx.map fun (b,i) =>
          if mode == 0 then b else if mode == 1 then 255 else
          if mode == 2 && i < 8 then b else 0
        if hd : data.length ≤ Aeneas.Std.Usize.max then
          let slice := packedSlice data hd
          let action := RustRoster.tape_scalar slice
          let .ok result := Aeneas.Std.Result.match action
            | throw (IO.userError "translated scalar failed or diverged")
          let got := TapeScalar.decode result
          unless got == TapeScalar.model data do
            throw (IO.userError s!"scalar mismatch {len} {mode}")
          let value : Bytes := match got.1 with
            | none => [0]
            | some x => 1 :: littleEndian 24 (TapeScalar.pack x)
          output := output ++ (([2,UInt8.ofNat mode] : Bytes) ++ littleEndian 8 len ++
                              value ++ littleEndian 8 got.2.length ++ got.2).toArray
          let .ok root := Aeneas.Std.Result.match (RustRoster.tape_root slice)
            | throw (IO.userError "translated root failed or diverged")
          let decoded := root.map TapeDigest.rootBytes
          unless decoded == TapeDigest.rootModel data do
            throw (IO.userError s!"root mismatch {len} {mode}")
          let rootBody : Bytes := match decoded with
            | none => [0]
            | some (d,(a,b),rest) =>
              [1] ++ d ++ TapeDigest.slot a ++ TapeDigest.slot b ++ littleEndian 8 rest.length ++ rest
          output := output ++ (([3,UInt8.ofNat mode] : Bytes) ++ littleEndian 8 len ++ rootBody).toArray
          let .ok sibling := Aeneas.Std.Result.match (RustRoster.tape_sibling slice)
            | throw (IO.userError "translated sibling failed or diverged")
          let fromBack := sibling.map TapeDigest.siblingBytes
          unless fromBack == cutBack data 32 do
            throw (IO.userError s!"sibling mismatch {len} {mode}")
          let backBody : Bytes := match fromBack with
            | none => [0]
            | some (d,rest) => [1] ++ d ++ littleEndian 8 rest.length ++ rest
          output := output ++ (([4,UInt8.ofNat mode] : Bytes) ++ littleEndian 8 len ++ backBody).toArray
          count := count + 3
        else throw (IO.userError "unrepresentable input")
      for n in [0, 1, 8, 16, 24, 32, 384, 432, 512, len, len+1, Aeneas.Std.Usize.max] do
        if hn : n ≤ Aeneas.Std.Usize.max then
          let w := machine n hn
          for rev in [false, true] do
            let action := if rev then RustRoster.tape_back p w else RustRoster.tape_front p w
            let expected := if rev then cutBack input n else cutFront input n
            let .ok result := Aeneas.Std.Result.match action
              | throw (IO.userError "translated reader failed or diverged")
            let got := result.map pairBytes
            unless got == expected do throw (IO.userError s!"mismatch {len} {n} {rev}")
            let body : Bytes := match got with
              | none => [0]
              | some (token, rest) =>
                [1] ++ littleEndian 8 token.length ++ token ++ littleEndian 8 rest.length ++ rest
            output := output ++ (([if rev then 1 else 0] : Bytes) ++ littleEndian 8 len ++
                                littleEndian 8 n ++ body).toArray
            count := count + 1
        else throw (IO.userError "unrepresentable width")
    else throw (IO.userError "unrepresentable input")
  IO.FS.writeBinFile dst ⟨output⟩
  IO.println s!"{count} normal returns, exact transport checks passed"
