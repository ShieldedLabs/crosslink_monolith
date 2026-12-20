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

private def runPair (statementPath proofPath : String) : IO (Option Nat) := do
  let some statement ← readBounded statementPath 238 | return none
  let some proof ← readBounded proofPath 1048576 | return none
  return RosterReference.check statement proof

private def runPairs : List String → IO Unit
  | statement :: proof :: rest => do
    match ← runPair statement proof with
    | some used => IO.println used
    | none => IO.println "reject"
    runPairs rest
  | _ => pure ()

def main (args : List String) : IO UInt32 := do
  if args.isEmpty || args.length % 2 != 0 then
    IO.eprintln "usage: lean --run RosterCli.lean STATEMENT PROOF [STATEMENT PROOF ...]"
    return 2
  runPairs args
  return 0
