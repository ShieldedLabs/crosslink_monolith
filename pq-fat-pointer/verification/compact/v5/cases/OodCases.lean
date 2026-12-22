import TapeOod

open Compact.Portable TapeOod RustPilot FlatSpec FlatProtocol

private def casesToRun : List (Nat × Nat) :=
  [(0,30), (31,18), (32,1), (39,3), (40,0), (47,2), (48,6), (55,7),
   (56,0), (56,1), (56,2), (56,18), (56,30), (57,5), (80,9), (88,25)] ++
  [(90,(shape 1024).mu)] ++
  ((levels (shape 1024)).filterMap fun l => if l.final then none else some (90,l.remaining))

private def record (x : Option Bytes × Cursor) : Bytes :=
  let root := match x.1 with
    | some d => 1 :: d
    | none => [0]
  let scalars := x.2.events.foldl (fun n e => match e with
    | .digest _ => n+2
    | .value _ => n+1
    | _ => n) 0
  let (a,_,next) := squeeze x.2.sponge
  let (b,_,_) := squeeze next
  root ++ littleEndian 8 scalars ++ littleEndian 24 a ++ littleEndian 24 b ++
    [if x.2.front.isEmpty then 1 else 0]

def main (args : List String) : IO Unit := do
  let [dst] := args | throw (IO.userError "output path required")
  let seed := Hash.hash "FS/init" (List.replicate 32 0x41 ++ List.replicate 32 0x73)
  let mut output : Array UInt8 := #[]
  for (len,n) in casesToRun do
    let data := (List.range len).map fun i => UInt8.ofNat (i * 113 + 5)
    if hs : data.length ≤ Aeneas.Std.Usize.max then
      if hn : n ≤ Aeneas.Std.Usize.max then
        let p := packedSlice data hs
        let state : TapeOod.Reader := ⟨p, ⟨seed, []⟩, []⟩
        let action := RustRoster.read_ood adapter state (machine n hn)
        let .ok result := Aeneas.Std.Result.match action
          | throw (IO.userError "translated opening failed or diverged")
        let header := littleEndian 8 len ++ littleEndian 8 n
        let got := record (answer result)
        let predicted := frontier n state.view
        unless got == record predicted do
          throw (IO.userError s!"translated opening and model differ: {len} {n}")
        match (opening n).run state.view with
        | none =>
          unless (answer result).1.isNone do throw (IO.userError "missed truncation")
        | some (root,after) =>
          unless got == record (some root,after) do throw (IO.userError "different state")
        output := output ++ (header ++ got).toArray
      else throw (IO.userError "unrepresentable count")
    else throw (IO.userError "unrepresentable input")
  IO.FS.writeBinFile dst ⟨output⟩
  IO.println s!"{casesToRun.length} commitment/draw/value cases"
