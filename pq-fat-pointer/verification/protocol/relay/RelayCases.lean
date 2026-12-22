import FlatObservation
import FlatPayload

/-! Test adapter. The separate raw batch and signature slots come from the
    signed Rust fixtures. They are never derived from the compact proof. -/

open FlatRelay FlatContract FlatSpec

private def read (file : String) : IO Bytes := do
  return (← IO.FS.readBinFile file).data.toList

private def check (cond : Bool) (label : String) : IO Unit :=
  unless cond do throw (IO.userError label)

private def toggleByte (xs : Bytes) (i : Nat) := xs.modify i (· ^^^ 1)

private def route (key : Request) (batch : Bytes) (log : List Entry) : String := Id.run do
  let v : Entry := ⟨key, some batch⟩
  let bad : Entry := ⟨key, some [1]⟩
  let fallback : Reply := some [2]
  let test (xs : List Entry) (n : Nat) (ask : Request) (other : Reply) :=
    match choose xs ⟨⟨ask, []⟩, n, other⟩ with
    | none => '-'
    | some [1] => 'B'
    | some [2] => 'F'
    | some bytes => if bytes == batch then 'V' else '?'
  let prior := journal [.publicPair key]
  let mut results := String.ofList [
    test prior 0 key none,
    test prior 0 key fallback,
    test log 0 key fallback,
    test log 1 key fallback,
    test [v, bad] 2 key fallback,
    test [bad, v] 2 key fallback,
    test [⟨key, none⟩, v] 2 key fallback]
  for i in [0, 78, 237] do
    results := results.push (test log 1 ⟨toggleByte key.statement i, key.proof⟩ fallback)
  for i in [3, 4, 5, 11, 12, key.proof.length - 1] do
    results := results.push (test log 1 ⟨key.statement, toggleByte key.proof i⟩ fallback)
  let longer := {key with proof := key.proof ++ [0]}
  results := results.push (test log 1 longer fallback)
  results := results.push (test log 1 {key with proof := key.proof.drop 1} fallback)
  return results.push (test [⟨longer, some [1]⟩, v] 2 key none)

def main (args : List String) : IO Unit := do
  let [stem, data] := args | throw (IO.userError "expected fixture stem and slot file")
  let st ← read (stem ++ ".public")
  let packet ← read (stem ++ ".v4")
  let raw ← read (stem ++ ".batch")
  let slots ← read data
  let key : Request := ⟨st, packet⟩
  let some s := decodeStatement st | throw (IO.userError "statement")
  let xs := journal [.publicPair key, .provingCall key raw]
  check (xs.length == 1 && payload xs == st.length + packet.length + raw.length) "journal"
  let ret := finish xs ⟨⟨key, [9]⟩, 1, none⟩
  check (ret.publicOutput.alternative == [9]) "changed public output"
  let some opened := ret.opening | throw (IO.userError "replay without opening")
  check (opened.statement.encode == st) "opening on other statement"
  check (Payload.fragment opened.statement opened.witness == slots) "different signature slots"
  check (Payload.assemble key slots == some raw) "different assembled witness"
  check ((Payload.assemble {key with proof := toggleByte packet 4} slots).isNone) "wrong suite"
  check ((Payload.assemble key (2 :: slots.drop 1)).isNone) "invalid slot tag"
  check ((retain (.provingCall key (toggleByte raw 0))).isNone) "other context"
  if s.seats.val ≤ 8 then
    check ((Payload.assemble key (slots ++ [0])).isNone) "extra slot data"
    check ((Payload.assemble key slots.dropLast).isNone) "truncated slots"
    check ((retain (.provingCall key (toggleByte raw (raw.length - 1)))).isNone) "bad signature"
    check ((Payload.assemble {key with proof := packet ++ [0]} slots).isNone) "trailing bytes"
  IO.println s!"signers={s.signers.card} frame={packet.length} slots={slots.length} batch={raw.length} routes={route key raw xs}"
