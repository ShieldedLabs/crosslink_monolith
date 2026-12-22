import FlatSelectedGame

/-! Exercise only the passive observer. Rust separately runs the native v4
    generator and verifier on these test inputs. A public projection here
    does not decide acceptance. -/

open FlatSpec FlatContract FlatRelay FlatOrigin

private def requireCase (ok : Bool) (why : String) : IO Unit :=
  unless ok do throw (IO.userError why)

private def loadBytes (file : String) : IO Bytes := do
  return (← IO.FS.readBinFile file).data.toList

private def loadPair (stem : String) : IO Request := do
  return ⟨← loadBytes (stem ++ ".public"), ← loadBytes (stem ++ ".v4")⟩

private def observeCase (stem : String) : IO (Request × Notice × Notice) := do
  let r ← loadPair stem
  let b : Input := ⟨r.statement, ← loadBytes (stem ++ ".batch")⟩
  let seen := observe (.call .managed b (some r))
  let unseen := observe (.call .outside b (some r))
  requireCase (unseen.signed.isNone && (observe (.imported r)).signed.isNone) "outside receipt"
  requireCase seen.signed.isSome "valid request missing"
  return (r, seen, unseen)

private def pairCase (stem : String) : IO Unit := do
  let (r, seen, unseen) ← observeCase stem
  let some b := seen.signed | throw (IO.userError "receipt missing")
  let some s := decodeStatement r.statement | throw (IO.userError "invalid statement")
  let past := [unseen, observe (.imported r), observe (.send ⟨r, r.proof⟩)]
  requireCase (saved past r.statement).isNone "public pair supplied an input"
  requireCase (saved ((past ++ [seen]).take 2) r.statement).isNone "future input"
  requireCase (saved (past ++ [seen]) r.statement == some b.batch) "missing exact input"
  requireCase (retained [seen, seen] == 2 * b.bytes) "repeat charge"
  for i in [0, 76, 78, 206] do
    requireCase (saved [seen] (r.statement.modify i (· ^^^ 1))).isNone "different statement"
  let short : Input := { b with statement := b.statement.dropLast }
  let cut : Input := { b with batch := b.batch.dropLast }
  requireCase (observe (.call .managed short none)).signed.isNone "short statement"
  requireCase (observe (.call .managed cut none)).signed.isNone "short batch"
  if s.seats.val == 1 then
    let bad : Input := { b with batch := b.batch.modify (b.batch.length - 1) (· ^^^ 1) }
    requireCase (observe (.call .managed bad none)).signed.isNone "bad signature"
    -- Test the observer on a simulated failure. No assertion that the
    -- deterministic generator actually failed on this input.
    requireCase (observe (.call .managed b none)).signed.isSome "failed call receipt"
  IO.println s!"{s.seats.val}\t{s.signers.card}\t{r.proof.length}\t{retained [seen]}\t{retained [unseen]}"

private def selectedKeys (s : Statement) (rows : Roster s) (xs : List Notice) : List Bool :=
  let w := Selection.build s rows (Selection.pool s rows xs)
  (List.finRange s.seats.val).map fun i => (w.signatureAt i).isSome

private def checkCount (s : Statement) (rows : Roster s) (xs : List Notice) (n : Nat) :
    IO Unit := do
  requireCase ((selectedKeys s rows xs).count true == n) "unexpected signer coverage"
  if s.seats.val == 8 && n < 8 then
    requireCase (Selection.finish s rows xs).isNone "incomplete witness"

-- Handle each additional source separately. Keeping all four signed
-- inputs live here can exhaust the interpreter's address space.
private def controlCase (s : Statement) (rows : Roster s) (a : Notice) (stem : String) :
    IO Unit := do
  let (_, control, _) ← observeCase stem
  requireCase (saved [control] s.encode).isNone "unexpected control statement"
  requireCase (Selection.pool s rows [control]).isEmpty "ineligible source"
  checkCount s rows [control] 0
  checkCount s rows [a, control] (s.seats.val * 7 / 8)

private def recoveredBytes (xs : List Notice) (x : Submission) : IO ByteArray := do
  let some raw := Selection.recover xs x | throw (IO.userError "join failed")
  return ⟨raw.toArray⟩

private def combineCase (dir out : String) : IO Unit := do
  requireCase (!(← System.FilePath.pathExists (dir ++ "/target.batch"))) "unexpected target batch"
  let target ← loadPair (dir ++ "/target")
  let some ⟨s, view⟩ := FlatAccess.inspect target | throw (IO.userError "missing target view")
  let (_, a, _) ← observeCase (dir ++ "/a")
  controlCase s view.rows a (dir ++ "/c")
  controlCase s view.rows a (dir ++ "/d")
  let (rb, b, opaqueB) ← observeCase (dir ++ "/b")
  let n := s.seats.val
  let part := n * 7 / 8
  requireCase (saved [a, b] target.statement).isNone "unexpected exact match"
  -- Retain only the coverage flags between checks. The observer still
  -- computes and validates the complete witness on the successful path.
  let left := selectedKeys s view.rows [a]
  let right := selectedKeys s view.rows [b]
  let overlap := ((left.zip right).filter fun p => p.1 && p.2).length
  requireCase (left.count true == part && right.count true == part) "source count"
  let x : Submission := ⟨target, rb.proof⟩
  let submitted := observe (.send x)
  let publicB := observe (.imported rb)
  let earlier := [a, submitted, b].take 1
  let cases : List (List Notice × Nat) :=
    [([], 0), ([a], part), ([b], part), ([a, a], part), ([a, opaqueB], part),
     ([a, publicB], part), (earlier, part), ([b, a], n)]
  for (xs, want) in cases do
    checkCount s view.rows xs want
  let union := (selectedKeys s view.rows [a, b]).count true
  let data ← recoveredBytes [a, b] x
  let reversed := Selection.build s view.rows (Selection.pool s view.rows [b, a])
  let reverseBytes : ByteArray := ⟨((Disclosed.batch s).encode reversed).toArray⟩
  requireCase (data == reverseBytes) "reverse order"
  IO.FS.writeBinFile out data
  IO.println s!"{n}\t{left.count true}\t{right.count true}\t{overlap}\t{union}\t{data.size}"

def main (args : List String) : IO Unit := do
  match args with
  | ["pair", stem] => pairCase stem
  | ["combine", dir, out] => combineCase dir out
  | _ => throw (IO.userError "expected pair STEM or combine DIR OUTPUT")
