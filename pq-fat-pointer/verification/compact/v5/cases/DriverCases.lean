import NativeSchedule

open Compact FlatSpec FlatContract FlatProtocol

def answer (method : String) : Verifier :=
  if method = "mixed" then Portable.run Portable.leanKernel
  else if method = "scheduled" then Portable.run Portable.TapeSchedule.kernel
  else if method = "physical" then Portable.run Portable.CompositeKernel.kernel
  else if method = "binding" then Portable.run Portable.NativeSchedule.kernel
  else reference

/-- Export the exact inputs to the Rust test harness. The test transport
    uses fixed-width 64-bit lengths. It is outside the certificate format. -/
def emit (dir : System.FilePath) (labelText : String) (c : Config) (st p : Bytes) : IO Unit := do
  let numbers := [c.version, c.profile, c.parameters.length, st.length, p.length]
  unless numbers.all (· < 2^64) do
    throw (IO.userError "test input overflows a u64 length")
  let header := numbers.flatMap (littleEndian 8)
  IO.FS.writeBinFile (dir / labelText)
    (ByteArray.mk ((header ++ c.parameters ++ st).toArray ++ p.toArray))

def check (method labelText : String) (c : Config) (st p : Bytes) (expected : Bool) : IO Unit := do
  if method = "compare" || method = "record" then
    emit "requests" labelText c st p
  let paths := match method with
    | "compare" => ["lean", "mixed", "scheduled", "physical", "binding"]
    | "record" => ["lean"]
    | _ => [method]
  for path in paths do
    let result := (answer path) c ⟨st, p⟩
    unless result = Outcome.answer expected do
      throw (IO.userError s!"{path} {labelText} did not return {expected}")
  IO.println s!"{labelText}\t{expected}"
  (← IO.getStdout).flush

def changeAt (b : Bytes) (n : Nat) := b.set n ((b[n]?.getD 0) ^^^ 1)

def main (args : List String) : IO Unit := do
  let [method, stem, kind] := args | throw (IO.userError "expected method stem kind")
  unless ["mixed", "scheduled", "physical", "binding", "lean", "compare", "record"].contains method &&
      ["full", "gates", "valid", "changed-hint", "changed-root", "changed-opening"].contains kind do
    throw (IO.userError "bad case selection")
  let st := (← IO.FS.readBinFile (stem ++ ".public")).data.toList
  let p := (← IO.FS.readBinFile (stem ++ ".v5")).data.toList
  if kind == "full" || kind == "gates" then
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
  if kind == "full" || kind == "changed-hint" then
    check method "changed-hint" cfg st (changeAt p 68) false
  if kind == "full" || kind == "changed-root" then
    check method "changed-root" cfg st (changeAt p 148) false
  if kind == "full" || kind == "changed-opening" then
    check method "changed-opening" cfg st (changeAt p (p.length-1)) false
  if kind == "full" || kind == "valid" then
    check method "valid" cfg st p true
