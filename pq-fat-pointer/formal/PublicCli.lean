import FlatPublic

/-! Deterministic tests on the public statements used by both test suites.
    Compare both bitmap policies and require rejection on changes to each
    caller pin. No proof data enter this decision. -/

open FlatContract FlatSpec

private def toggle {n : Nat} (xs : Octets (n+1)) : Octets (n+1) :=
  ⟨xs.val.modify 0 (fun x => x ^^^ 1), by simp [xs.property]⟩

private def inspectStatement (st : Bytes) : IO Unit := do
  let some s := decodeStatement st | IO.println "reject"
  let fixed := Caller.fixed s
  let supplied := Caller.submitted s
  let pass := screen s
  if (fixed.read st).isSome != pass || (supplied.read st).isSome != pass then
    throw (IO.userError "inconsistent caller screen")
  if pass then
    let changed := toggle s.bitmap
    let other := { s with bitmap := changed }
    if ((Caller.fixed other).read st).isSome || ((Caller.submitted other).read st).isNone then
      throw (IO.userError "unexpected bitmap policy decision")
    for ctx in [fixed, supplied] do
      let v := s.vote
      for altered in [
        { ctx with vote := { v with namespaceId := toggle v.namespaceId } },
        { ctx with vote := { v with tfcHash := toggle v.tfcHash } },
        { ctx with vote := { v with height := v.height + 1 } },
        { ctx with vote := { v with round := v.round + 1 } },
        { ctx with seats := s.seats + 1 },
        { ctx with rosterRoot := toggle s.rosterRoot }] do
        if (altered.read st).isSome then
          throw (IO.userError "caller accepted a changed pin")
  IO.println (if pass then "eligible" else "reject")

def main (paths : List String) : IO Unit := do
  if paths.isEmpty then throw (IO.userError "expected public statement files")
  for path in paths do inspectStatement (← IO.FS.readBinFile path).toList
