import WideChecks

/- Run on a fresh stock build. Only the public test fields are loaded. -/
open FlatSpec Aeneas.Std RustPilot Compact

def pair (i : Nat) (xs : List UInt8) : IO UInt8 := do
  let nibble (b : UInt8) : IO Nat := do
    if 48 ≤ b ∧ b ≤ 57 then return b.toNat - 48
    if 97 ≤ b ∧ b ≤ 102 then return b.toNat - 87
    throw (IO.userError "non-hex")
  return UInt8.ofNat (16 * (← nibble xs[2*i]!) + (← nibble xs[2*i+1]!))

def fixtureField (row title : String) : IO Bytes := do
  let [label, word] := row.splitOn "\t" | throw (IO.userError "expected two columns")
  let xs := word.toUTF8.data.toList
  unless title == label && xs.length % 2 == 0 do throw (IO.userError title)
  (List.range (xs.length / 2)).mapM (pair · xs)

def main (args : List String) : IO Unit := do
  let [file] := args | throw (IO.userError "expected the node fixture")
  let [a,b,c,d] := (← IO.FS.lines file).toList | throw (IO.userError "expected four fields")
  let h ← fixtureField a "committed"
  let rows ← fixtureField b "rows"
  let st ← fixtureField c "statement"
  let id ← fixtureField d "identity"
  let some s := decodeStatement st | throw (IO.userError "statement")
  let some r := decodeRows s rows | throw (IO.userError "roster")
  unless s.encode == st && ((voteWire s.vote).val.drop 32 == h.take 44) &&
      s.bitmap.val == (h.drop 46).take 2 ++ List.replicate 126 0 &&
      s.vote.identity.val == id && rosterBytes r == rows && rosterDigest r == s.rosterRoot &&
      s.seats.val == 3 && s.signers.card == 2 do
    throw (IO.userError "node bytes disagree with the Lean application")
  let hints := List.replicate 160 (0 : UInt8)
  let data := rows ++ hints
  let ok := some (rows, hints, [])
  unless RosterReference.admit st data == ok do throw (IO.userError "admission")
  if hs : st.length ≤ Usize.max then
    if hp : data.length ≤ Usize.max then
      unless executeParts st data hs hp == some ok do throw (IO.userError "extracted admission")
      let packed := packedSlice st hs
      for lock in [false, true] do
        unless Portable.observe (RustRoster.matches_expected packed lock packed) =
            FlatContract.Outcome.answer true do throw (IO.userError "pinning")
      IO.println "Zebra v5 agreement passed for the template, signer bitmap, identity, roster and admission."
      return
  throw (IO.userError "unrepresentable slices")
