import DisclosedVote

/-!
Adapter for public files containing the signatures themselves. The Lean
theorem Disclosed.checkArrays_iff covers decoding and the decision after
the host reads two byte arrays. The optional trace comparison and file I/O
are test instrumentation. This entry point never checks a compact proof.
-/

open FlatSpec

private def testPair (statement batch : ByteArray) (trace : Bool) : IO (Bool × Bool) := do
  let valid := Disclosed.checkArrays statement batch
  -- The largest eight-position batch contains 214 + 8 * 6725 bytes.
  if trace && statement.size == 238 && batch.size ≤ 54014 then
    if let some ⟨s, w⟩ := Disclosed.decode statement.data.toList batch.data.toList then
      if s.seats.val ≤ 8 then
        if (FlatTrace.program s w).eval != valid then
          throw (IO.userError "disclosed computation disagrees with direct verification")
        return (valid, true)
  return (valid, false)

private def runPairs (trace : Bool) : List String → IO Unit
  | statement :: batch :: rest => do
    let (valid, traced) ← testPair (← IO.FS.readBinFile statement) (← IO.FS.readBinFile batch) trace
    IO.println ((if valid then "accept" else "reject") ++ (if traced then " traced" else ""))
    runPairs trace rest
  | _ => pure ()

def main (args : List String) : IO UInt32 := do
  let trace := args.head? == some "--trace"
  let args := if trace then args.drop 1 else args
  if args.isEmpty || args.length % 2 != 0 then
    IO.eprintln "usage: lean --run WitnessCli.lean [--trace] STATEMENT BATCH [STATEMENT BATCH ...]"
    return 2
  runPairs trace args
  return 0
