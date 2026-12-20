import RosterReference

/-! File adapter for differential testing. IO errors propagate to the caller. -/

/-- Consume at most one byte beyond the limit, even across short reads.
    Only convert a complete, in-bounds file to a list. -/
private def readBounded (path : System.FilePath) (limit : Nat) :
    IO (Option (List UInt8)) :=
  IO.FS.withFile path .read fun handle => do
    let mut bytes := ByteArray.empty
    for _ in [0 : limit + 1] do
      let chunk ← handle.read (limit + 1 - bytes.size).toUSize
      if chunk.isEmpty then return some bytes.toList
      if limit < bytes.size + chunk.size then return none
      bytes := bytes ++ chunk
    return none

private def runPair (regions : Bool) (statementPath proofPath : String) : IO (Option String) := do
  let some statement ← readBounded statementPath 238 | return none
  let some proof ← readBounded proofPath 1048576 | return none
  let decision := RosterReference.check statement proof
  if !regions then return decision.map toString
  match decision, RosterReference.admit statement proof with
  | none, none => return none
  | some used, some (rows, hints, body) =>
    unless used = rows.length + hints.length && (rows ++ hints ++ body == proof) do
      throw (IO.userError "inconsistent proof regions")
    return some s!"{used} {rows.length} {hints.length} {body.length}"
  | _, _ => throw (IO.userError "admission disagreement")

private def runPairs (regions : Bool) : List String → IO Unit
  | statement :: proof :: rest => do
    match ← runPair regions statement proof with
    | some used => IO.println used
    | none => IO.println "reject"
    runPairs regions rest
  | _ => pure ()

def main (args : List String) : IO UInt32 := do
  let regions := args.head? == some "--regions"
  let args := if regions then args.drop 1 else args
  if args.isEmpty || args.length % 2 != 0 then
    IO.eprintln "usage: lean --run RosterCli.lean [--regions] STATEMENT PROOF [STATEMENT PROOF ...]"
    return 2
  runPairs regions args
  return 0
