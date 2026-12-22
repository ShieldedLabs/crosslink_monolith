import CompactAgreement
import RosterTree

open Compact FlatSpec FlatContract FlatProtocol

def answer (method : String) : Verifier :=
  if method = "mixed" then Portable.run Portable.Tree.interpreted else reference

def check (method labelText : String) (c : Config) (st p : Bytes) (expected : Bool) : IO Unit := do
  let result := (answer method) c ⟨st, p⟩
  unless result = Outcome.answer expected do
    throw (IO.userError s!"{method} {labelText} did not return {expected}")
  IO.println s!"{labelText}\t{expected}"
  (← IO.getStdout).flush

def changeAt (b : Bytes) (n : Nat) := b.set n ((b[n]?.getD 0) ^^^ 1)

def main (args : List String) : IO Unit := do
  let [method, stem, kind] := args | throw (IO.userError "expected method stem kind")
  unless ["mixed", "lean"].contains method && ["full", "gates", "valid"].contains kind do
    throw (IO.userError "bad case selection")
  let st := (← IO.FS.readBinFile (stem ++ ".public")).data.toList
  let p := (← IO.FS.readBinFile (stem ++ ".v5")).data.toList
  if kind != "valid" then
    -- A compact, structurally admissible payload with a partial transcript.
    -- Keep it short for direct evaluation of the list-based Rust model.
    let data := (p.drop 12).take 136
    let frame := marker ++ littleEndian 4 data.length ++ data
    for i in [:12] do
      check method s!"frame-{i}" cfg st (changeAt frame i) false
    for i in [:12] do
      check method s!"short-{i}" cfg st (frame.take i) false
    check method "long-statement" cfg (0 :: st) frame false
    check method "short-statement" cfg st.tail frame false
    check method "wrong-version" {cfg with version := 4} st frame false
    check method "wrong-profile" {cfg with profile := 2} st frame false
    check method "wrong-suite" {cfg with parameters := [2,1,0,0]} st frame false
    check method "parameters-suffix" {cfg with parameters := [1,1,0,0,0]} st frame false
    check method "short-roster" cfg st (marker ++ littleEndian 4 1 ++ [0]) false
    check method "no-transcript" cfg st frame false
    check method "extra-byte" cfg st (frame ++ [0]) false
    check method "roster" cfg st (changeAt frame 12) false
    check method "commitment-first" cfg (changeAt st 206) frame false
    check method "commitment-last" cfg (changeAt st 237) frame false
    check method "bitmap" cfg (changeAt st 78) frame false
    check method "oversize" cfg st (List.replicate (cap+1) 0) false
    if kind == "full" then
      check method "changed-hint" cfg st (changeAt p 68) false
      check method "changed-root" cfg st (changeAt p 148) false
      check method "changed-opening" cfg st (changeAt p (p.length-1)) false
  if kind != "gates" then check method "valid" cfg st p true
