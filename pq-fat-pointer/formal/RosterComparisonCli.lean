import FlatRosterComparison

/-! Development comparison of public test files. This driver needs the raw
    signed batch. It never authenticates a proof body or hint contents. -/

open FlatSpec FlatContract

private def check (fixed : Bool) (pins st data proof : ByteArray) : IO Unit := do
  let some s := decodeStatement pins.data.toList
    | throw (IO.userError "expected a complete reference statement")
  let ctx := if fixed then Caller.fixed s else Caller.submitted s
  match RosterComparison.checkArrays ctx st data proof with
  | none => IO.println "no match"
  | some (hints, body) =>
    unless proof.data.toList.drop (52 * s.seats.val) == hints ++ body do
      throw (IO.userError "the returned suffix differs from the original bytes")
    IO.println s!"match {hints.length} {body.length}"

private def cases : List String → IO Unit
  | mode :: pins :: st :: data :: proof :: rest => do
    unless mode == "fixed" || mode == "submitted" do
      throw (IO.userError "expected fixed or submitted bitmap")
    check (mode == "fixed") (← IO.FS.readBinFile pins) (← IO.FS.readBinFile st)
      (← IO.FS.readBinFile data) (← IO.FS.readBinFile proof)
    cases rest
  | [] => pure ()
  | _ => throw (IO.userError "expected a bitmap policy, reference statement, statement, batch and proof")

def main (args : List String) : IO Unit := do
  if args.isEmpty then throw (IO.userError "missing comparison cases")
  cases args
