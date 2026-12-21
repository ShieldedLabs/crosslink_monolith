import RecPlaced

/-!
Agreement tests only. Reads the observations from the Rust fixture driver.
The field implementation here is a slow, independent, executable adapter.
The symbolic field proofs in RecCircuit do not assume this adapter is correct.
-/
open RecursiveV3 RecursiveV3.Schedule FatPointer.Blake3 FatPointer.MergeAuth
open System (FilePath)

def ensureCase (b : Bool) (why : String) : IO Unit :=
  unless b do throw (IO.userError why)

def nat (s : String) : IO Nat := do
  let some n := s.toNat? | throw (IO.userError s!"bad natural number {s}")
  return n

def csv (s : String) : IO (List Nat) := (s.splitOn ",").mapM nat

def rows (dir : FilePath) (name : String) : IO (Array (List String)) := do
  let lines ← IO.FS.lines (dir / name)
  return lines.map (·.splitOn "\t")

def checkDimensions (dir : FilePath) : IO Unit := do
  let shapes ← rows dir "shapes.tsv"
  ensureCase (shapes.size == 1024) "incomplete shape sweep"
  for row in shapes, i in [:1024] do
    let [n, mu, lanes] := row | throw (IO.userError "shape fields")
    let s := stack (i+1)
    ensureCase ((← nat n) == i+1 && s.mu == (← nat mu) && s.lanes == (← nat lanes)) "stack dimensions"
  let profiles ← rows dir "profiles.tsv"
  ensureCase (profiles.size == 60) "incomplete profile sweep"
  for row in profiles, i in [:60] do
    let [rate, ms, fs, rs, qs] := row | throw (IO.userError "profile fields")
    let r ← nat rate
    let mu ← nat ms
    ensureCase (r == 1 + i/15 && mu == 16 + i%15 && (← csv qs) == counts r mu) "query table"
    ensureCase ((← csv fs) == 6 :: List.replicate (slots mu) 4) "level folds"
    ensureCase ((← csv rs) == (List.range (slots mu + 1)).map fun j => r + 3*j) "level rates"
  IO.println "1024 signer counts and 60 WHIR schedules matched"

/-- The serializer uses only the positions, row and sibling data in each job.
The adapter checks field coefficients separately in checkProjection. -/
abbrev Opened := Obligation Nat × Circuit.Witness

def checkParent (dir : FilePath) (row : List String) (totals : Std.HashMap String Nat)
    (batches reductions : Std.HashMap String (List UInt8))
    (forest : Std.HashMap String (List Segments.Size))
    (opened : Std.HashMap String (List Opened)) : IO Nat := do
  let [name, rate, arity, log, nslots, flags, calls] := row | throw (IO.userError "parent fields")
  let path := dir / name
  let raw ← IO.FS.readBinFile (path / "public")
  let n ← nat arity
  let r ← nat rate
  let mu ← nat log
  let k ← nat nslots
  let bits ← csv flags
  ensureCase (n == bits.length && raw.size == n*238) "statement framing"
  let ss ← (List.range n).mapM fun i => do
    let some s := FlatSpec.decodeStatement (raw.extract (238*i) (238*i+238)).toList
      | throw (IO.userError "invalid statement")
    return s
  let bs := (← IO.FS.readBinFile (path / "certificate")).toList
  let some e := Schedule.parse r ss bs | throw (IO.userError s!"rejected parent frame {name}")
  ensureCase (Schedule.plan r ss == some mu && slots mu == k && e.parts.length == n &&
    e.records.length == n) "plan and parts"
  ensureCase (e.body == (← IO.FS.readBinFile (path / "body")).toList) "parent boundary"
  let observed := (← IO.FS.readBinFile (path / "seed")).toList
  ensureCase (seedBytes r ss (recordsWire e.records) == observed) "ordered seed preimage"
  ensureCase (RecursiveV3.write (sizes ss) e.parts e.body == bs) "reconstructed parent"
  let mut expectedCalls := 0
  let mut spans := []
  let mut files := []
  let mut whole : List Opened := []
  for part in e.parts, record in e.records, flag in bits, i in [:n] do
    let label := if name == "full" then s!"full{i}" else
      (if i%2 == 0 then "a" else "b") ++ rate
    let some nc := totals[label]? | throw (IO.userError "no trees for child")
    let some child := forest[label]? | throw (IO.userError "missing allocation")
    let some saved := opened[label]? | throw (IO.userError "no openings for child")
    whole := whole ++ saved
    files := files ++ [(part, (← IO.FS.readBinFile (dir / s!"{label}.flat")).toList)]
    spans := spans ++ child
    expectedCalls := expectedCalls + nc
    let publicBytes ← IO.FS.readBinFile (dir / s!"{label}.statement")
    ensureCase (publicBytes == raw.extract (238*i) (238*i+238)) "statement order"
    ensureCase (reductions[label]? == some part.reduction) "standalone child reduction"
    ensureCase (batches[label]? == some part.scalars) "slot from actual query batch"
    ensureCase (flag ≤ 1) "flag value"
    ensureCase (record.reuse == (flag == 1)) "roster flag"
    ensureCase (part.reduction == (← IO.FS.readBinFile (path / s!"{i}.prefix")).toList) "child prefix"
    ensureCase (part.scalars == (← IO.FS.readBinFile (path / s!"{i}.slots")).toList) "supplied values"
  let jobs := whole.map Prod.fst
  let openings := whole.map Prod.snd
  ensureCase (Relay.rebuild e.parts jobs openings == some files) "ordered child completion"
  if name == "full" then
    ensureCase ((Relay.rebuild e.parts jobs (openings.drop 1)).isNone &&
      (Relay.rebuild e.parts (jobs ++ jobs.take 1) openings).isNone) "missing or surplus input"
    ensureCase (n == 2 && ss.all (fun s => count s == 1024) &&
      (ss[0]?.map (·.vote.height.val)) != (ss[1]?.map (·.vote.height.val))) "full fixture"
  let seen ← rows path "segments.tsv"
  let expected := Segments.emit Segments.zero spans
  ensureCase (seen.size == expected.length) "forest length"
  for seg in expected, actual in seen do
    ensureCase (actual == [toString seg.start.rows, toString seg.len.rows,
      toString seg.len.checks]) "forest segment"
  let c ← nat calls
  ensureCase (c == expectedCalls && c > 0 && c ≤ 106272) "forest bound"
  IO.println s!"{name} matched {n} ordered child files, {c} calls, {bs.length} parent bytes"
  return c

/-- Small malformed frames exercise the raw reader. Its suffix is opaque. -/
def checkMalformed : IO Unit := do
  let first : Part := ⟨[5, 6, 8], List.replicate 24 7⟩
  let second : Part := ⟨[1, 2], List.replicate 24 8⟩
  let third : Part := ⟨[5, 6, 0], List.replicate 24 19⟩
  let ns := [2, 2, 2]
  let ps := [first, second, third]
  let wire := RecursiveV3.write ns ps []
  let some e := Reader.read 1 ns wire | throw (IO.userError "three records")
  ensureCase (e.parts == ps && e.records.map (·.reuse) == [false, false, true]) "first roster"
  for i in [:wire.length] do
    ensureCase (Reader.read 1 ns (wire.take i)).isNone "truncated record"
  for i in [:256] do
    let altered := wire.set 8 (UInt8.ofNat i)
    ensureCase ((Reader.read 1 ns altered).isSome == (i == 0)) "first flag"
  for i in [1, 2, 3] do
    ensureCase (Reader.read 1 ns (wire.set (9+i) 255)).isNone "excess record length"
  ensureCase (Reader.read 1 [2,2,1] wire).isNone "mis-sized reference"
  ensureCase (Reader.read 2 ns wire).isNone "extra slot"
  ensureCase (Reader.read 1 ns (wire.set 0 0)).isNone "tag"
  let some suffix := Reader.read 1 ns (wire ++ [77]) | throw (IO.userError "body")
  ensureCase (suffix.body == [77]) "discarded opaque tail"
  IO.println s!"{wire.length} truncations, 256 first flags and 7 other envelope cases matched"

namespace TestField

abbrev Scalar := UInt64 × UInt64 × UInt64

def plus (x y : Scalar) : Scalar :=
  (x.1 ^^^ y.1, x.2.1 ^^^ y.2.1, x.2.2 ^^^ y.2.2)

/-- Shift and reduce by X^64 + X^4 + X^3 + X + 1. -/
def times (x y : UInt64) : UInt64 := Id.run do
  let mut a := x
  let mut b := y
  let mut r : UInt64 := 0
  for _ in [:64] do
    if b &&& 1 != 0 then r := r ^^^ a
    a := (a <<< 1) ^^^ (if (a >>> 63) == 0 then 0 else 27)
    b := b >>> 1
  return r

def scale (x : Scalar) (k : UInt64) : Scalar :=
  (times x.1 k, times x.2.1 k, times x.2.2 k)

/-- Three limbs in the basis 1, Y, Y² with Y³ = Y + 1. -/
def mul (x y : Scalar) : Scalar :=
  let byY (a : Scalar) : Scalar := (a.2.2, a.1 ^^^ a.2.2, a.2.1)
  plus (scale x y.1) (plus (scale (byY x) y.2.1) (scale (byY (byY x)) y.2.2))

def limb (bs : ByteArray) (offset : Nat) : UInt64 := Id.run do
  let mut k : UInt64 := 0
  for i in [:8] do
    k := k ||| (bs[offset+i]!.toUInt64 <<< UInt64.ofNat (8*i))
  return k

def scalar (bs : ByteArray) (index : Nat) : Scalar :=
  let o := 24*index
  (limb bs o, limb bs (o+8), limb bs (o+16))

end TestField

def word32 (bs : ByteArray) (off : Nat) : Word :=
  BitVec.ofNat 32 (bs[off]!.toNat + 256*bs[off+1]!.toNat +
    65536*bs[off+2]!.toNat + 16777216*bs[off+3]!.toNat)

def digestAt (bs : ByteArray) (off : Nat) : Digest := Vector.ofFn fun i => word32 bs (off + 4*i.val)
def messageAt (bs : ByteArray) (off : Nat) : Message := Vector.ofFn fun i => word32 bs (off + 4*i.val)

/-- Recompute every expected block from the direct paths and compare all 36
words with the physical trace used by the prover. -/
def checkCall (bs : ByteArray) (row : Nat) (b : Block) : IO Digest := do
  let i := 144*row
  let flags : Vector Word 4 := Vector.ofFn fun j => word32 bs (i + 96 + 4*j.val)
  let out := compress b
  ensureCase (digestAt bs i == b.key && messageAt bs (i+32) == b.message &&
    flags == b.control && digestAt bs (i+112) == out) s!"compression row {row}"
  for h : j in [:18] do
    let col : FatPointer.Wiring.Col := ⟨j, h.upper⟩
    ensureCase ((TestField.limb bs (i+8*j)).toNat == Physical.cell b out col)
      s!"packed column {row} {j}"
  return out

structure TreeCase where
  label : String
  rate : Nat
  mu : Nat
  lanes : Nat
  level : Nat
  height : Nat
  width : Nat
  used : Nat
  skip : Nat
  leaves : Nat
  nodes : Nat
  positions : List Nat
  starts : List Nat
  links : Array Nat

def treeCase (row : List String) : IO TreeCase := do
  let [label, r, m, lanes, l, d, w, u, k, a, b, ps, ss, cs] := row
      | throw (IO.userError "tree fields")
  return ⟨label, ← nat r, ← nat m, ← nat lanes, ← nat l, ← nat d, ← nat w, ← nat u,
    ← nat k, ← nat a, ← nat b, ← csv ps, ← csv ss, (← csv cs).toArray⟩

def TreeCase.offset (c : TreeCase) (i : Nat) := 32 + i*(8*c.width + 32*c.height)

/-- All occurrences contribute, even when their physical block is shared. -/
def checkProjection (c : TreeCase) (paths checks : ByteArray) : IO (List UInt8) := do
  let last := c.level == slots c.mu
  let n := c.positions.length
  let w := c.width
  ensureCase (n ≥ 2 && checks.size == 24 * (w+n+if last then 0 else 1)) "projection shape"
  let mut batch : TestField.Scalar := (0,0,0)
  let mut power : TestField.Scalar := (1,0,0)
  for i in [:n] do
    let mut value : TestField.Scalar := (0,0,0)
    for j in [:w] do
      let x := TestField.limb paths (c.offset i + 8*j)
      if j < w-c.used then ensureCase (x == 0) "row padding"
      value := TestField.plus value (TestField.scale (TestField.scalar checks j) x)
    let y := TestField.scalar checks (w+i)
    if last then
      ensureCase (value == y) s!"individual row {i}"
    else
      ensureCase (y == power) "batch powers"
      batch := TestField.plus batch (TestField.mul y value)
      power := TestField.mul power (TestField.scalar checks (w+1))
  if last then return []
  ensureCase (batch == TestField.scalar checks (w+n)) "row batch"
  return (checks.extract (24*(w+n)) checks.size).toList

def digestWord (d : Digest) (lane : FatPointer.Wiring.Lane) : Nat :=
  Physical.pair d lane.val

/-- Interpret all 18 base columns of the recorded call tape using the
modeled fixed and copy checks. Sources must precede their consumers.
An absent sibling has no copy instruction. -/
def checkWires (c : TreeCase) (tape : ByteArray) (start root : Digest) : IO Unit := do
  let n := c.leaves+c.nodes
  let stride := c.width/8-c.skip
  let read (i : Fin n) (j : FatPointer.Wiring.Col) :=
    (TestField.limb tape (144*i.val + 8*j.val)).toNat
  let fetch (cursor link : Nat) : IO (Option (Fin n)) := do
    if link == 0 then return none
    if h : 0 < link ∧ link ≤ cursor ∧ link ≤ n then return some ⟨link-1, by omega⟩
    throw (IO.userError "forward tree reference")
  for h : i in [:n] do
    let atRow : Fin n := ⟨i, h.2.1⟩
    let ctrl := Layout.control i c.leaves stride c.skip
    let kind : Destinations.Kind Nat n ←
      if i < c.leaves then
        if ctrl.1 then
          pure (.first (digestWord start) ⟨(c.width-c.used)%8, by omega⟩)
        else do
          let some prev ← fetch i i | throw (IO.userError "missing previous row")
          pure (.next prev)
      else do
        let k := 2*(i-c.leaves)
        pure (.node (digestWord Sparse.nodeKey) (← fetch i c.links[k]!) (← fetch i c.links[k+1]!))
    let expected := if i+1 == n then some (digestWord root) else none
    let rule : Destinations.Rule Nat n := ⟨kind, 64 + 2^32 * ctrl.2.2, expected⟩
    for j in List.finRange 18 do
      if let some src := Destinations.atColumn rule j then
        ensureCase (read atRow j == Destinations.value read src) s!"wire {i} {j.val}"

abbrev Frontier := Std.HashMap Nat (Digest × Nat)

/-- The second coordinate is the one-based call number. Zero is reserved for
the sibling supplied by a path that has no corresponding physical call. -/
def checkTree (dir : FilePath) (c : TreeCase) :
    IO (Nat × List UInt8 × List Nat × List FlatSpec.Bytes × Opened) := do
  let stem := s!"{c.label}-{c.level}"
  let paths ← IO.FS.readBinFile (dir / (stem ++ ".paths"))
  let calls ← IO.FS.readBinFile (dir / (stem ++ ".calls"))
  let checks ← IO.FS.readBinFile (dir / (stem ++ ".checks"))
  let (d, w, qs) := (c.height, c.width, c.positions)
  ensureCase (c.level ≤ slots c.mu && d == depth c.rate c.mu c.level &&
    (counts c.rate c.mu)[c.level]? == some qs.length && qs.all (· < 2^d)) "schedule"
  ensureCase (w == (if c.level == 0 then 64 else 48) &&
    c.used == (if c.level == 0 then c.lanes else 48) &&
    0 < c.used && c.used ≤ w && c.skip == (w-c.used)/8) "width"
  ensureCase (paths.size == c.offset qs.length && calls.size == 144*(c.leaves+c.nodes) &&
    c.links.size == 2*c.nodes) "path and trace lengths"
  let slot ← checkProjection c paths checks
  let blocks := w/8 - c.skip
  let order := qs.eraseDups.mergeSort
  ensureCase (c.leaves == order.length * blocks &&
    c.starts == qs.map (fun q => order.idxOf q * blocks)) "leaf offsets"
  ensureCase (c.nodes == Capacity.nodes d qs) "distinct parents"
  for q in qs, i in [:qs.length] do
    let a := c.offset i
    let b := c.offset (qs.idxOf q)
    ensureCase (paths.extract a (a+8*w) == paths.extract b (b+8*w)) "shared row"
  let start := prefixCV Sparse.leafKey true (List.replicate c.skip Circuit.zeroBlock)
  checkWires c calls start (digestAt paths 0)
  let mut cursor := 0
  let mut front : Frontier := {}
  let mut active := order
  let mut retained : Std.HashMap Nat Circuit.Row := {}
  let mut missing : Std.HashMap (Nat × Nat) Digest := {}
  for q in order do
    let base := c.offset (qs.idxOf q)
    let mut cv := start
    let mut pieces := #[]
    for j in [c.skip:w/8] do
      let msg := messageAt paths (base+64*j)
      pieces := pieces.push msg
      cv ← checkCall calls cursor (block cv (j == 0) (j+1 == w/8) msg)
      cursor := cursor + 1
    let head::tail := pieces.toList | throw (IO.userError "empty leaf")
    retained := retained.insert q ⟨head, tail⟩
    front := front.insert q (cv, cursor)
  for j in [:d] do
    let mut side := front
    for q in qs, i in [:qs.length] do
      let p := Sparse.peer (q / 2^j)
      let v := digestAt paths (c.offset i + 8*w + 32*j)
      match side[p]? with
      | some (h, _) => ensureCase (h == v) "inconsistent sibling"
      | none =>
        side := side.insert p (v, 0)
        missing := missing.insert (d-j-1,p) v
    let ups := (Sparse.parents active).mergeSort
    let mut next : Frontier := {}
    for p in ups do
      let some (left, a) := side[2*p]? | throw (IO.userError "left")
      let some (right, b) := side[2*p+1]? | throw (IO.userError "right")
      let link := 2*(cursor-c.leaves)
      ensureCase ((a > 0 || b > 0) && c.links[link]? == some a && c.links[link+1]? == some b)
        "parent link"
      let out ← checkCall calls cursor (block Sparse.nodeKey true true (left ++ right))
      cursor := cursor + 1
      next := next.insert p (out, cursor)
    active := ups
    front := next
  ensureCase (front.size == 1 && front[0]? == some (digestAt paths 0, cursor) &&
    cursor == c.leaves+c.nodes) "tree root"
  -- No challenge is read by the serializer. Only its public geometry
  -- and the physical message blocks and missing digests are inputs.
  let q : Circuit.Query Nat := ⟨if c.level == 0 then .initial else .subsequent,
    c.used, List.replicate (if c.level == 0 then 6 else 4) 0, qs, d, digestAt paths 0⟩
  let coords := Suffix.sides d qs
  ensureCase (retained.size == (Openings.order qs).length &&
    (Openings.order qs).all retained.contains &&
    missing.size == coords.length && coords.all missing.contains) "coverage of suffix tokens"
  let w : Circuit.Witness :=
    ⟨fun p => retained.getD p ⟨Circuit.zeroBlock,[]⟩,
      fun level p => missing.getD (level,p) Sparse.leafKey⟩
  let parts := Suffix.data q w
  ensureCase (parts.map List.length == Suffix.sizesOf q) "public token sizes"
  -- This run exercises serialization independently of field arithmetic.
  let job : Obligation Nat := if c.level == slots c.mu then .finalRows q (fun _ => 0)
    else .batch q 0 0
  return (order.length, slot, Suffix.sizesOf q, parts, job, w)

def main (args : List String) : IO Unit := do
  let [dir] := args | throw (IO.userError "expected a case directory")
  let path := FilePath.mk dir
  checkMalformed
  checkDimensions path
  let specs := (List.range 4).flatMap fun j =>
    [(s!"a{j+1}",j+1,4), (s!"b{j+1}",j+1,6)]
  let trees ← rows path "trees.tsv"
  let mut totals : Std.HashMap String Nat := {}
  let mut batches : Std.HashMap String (List UInt8) := {}
  let mut forest : Std.HashMap String (List Segments.Size) := {}
  let mut reductions : Std.HashMap String (List UInt8) := {}
  let mut opened : Std.HashMap String (List Opened) := {}
  let mut highest := 0
  let mut suffixBytes := 0
  let mut ix := 0
  let mut samples := 0
  let mut unique := 0
  let mut calls := 0
  for (label,r,n) in specs ++ [("full0",1,1024),("full1",1,1024)] do
    let s := stack n
    let mut count := 0
    let mut sizesPerTree : List Segments.Size := []
    let mut scalars := []
    let mut saved := []
    let mut widths := []
    let mut tokens := []
    for level in [:(slots s.mu)+1] do
      let some row := trees[ix]? | throw (IO.userError s!"missing {label}-{level}")
      let c ← treeCase row
      ensureCase (c.label == label && c.level == level && c.rate == r &&
        c.mu == s.mu && c.lanes == s.lanes) "tree plan"
      let (distinct, slot, sizes, parts, entry) ← checkTree path c
      saved := saved ++ [entry]
      widths := widths ++ sizes
      tokens := tokens ++ parts
      let ncheck := if c.level == slots s.mu then c.positions.length else 1
      sizesPerTree := sizesPerTree ++ [⟨c.leaves+c.nodes, ncheck⟩]
      samples := samples + c.positions.length
      unique := unique + distinct
      count := count + c.leaves + c.nodes
      scalars := scalars ++ slot
      ix := ix + 1
    let flat := (← IO.FS.readBinFile (path / s!"{label}.flat")).toList
    let some (seen, pre) := Tokens.read widths flat
      | throw (IO.userError "flat opening cursor")
    let suffix := Tokens.pack tokens
    ensureCase (seen == tokens && pre ++ suffix == flat) "reconstructed child bytes"
    ensureCase (pre.length == Packed.childBytes n n && pre.length ≤ 145944 &&
      suffix.length ≤ 519552 && flat.length ≤ 665496) "child budget"
    highest := max highest pre.length
    suffixBytes := suffixBytes + suffix.length
    forest := forest.insert label sizesPerTree
    opened := opened.insert label saved
    reductions := reductions.insert label pre
    totals := totals.insert label count
    batches := batches.insert label scalars
    calls := calls + count
  ensureCase (ix == trees.size && unique < samples) "tree and repeated-query coverage"
  IO.println s!"{ix} trees, {samples} queries, {unique} distinct leaves, {calls} BLAKE3 calls matched"
  IO.println s!"10 standalone children rebuilt, {suffixBytes} suffix bytes, largest prefix {highest} bytes"
  let parents ← rows path "parents.tsv"
  let labels := ((List.range 7).map fun j => (s!"m1x{j+2}",1,j+2)) ++
    [("m2x2",2,2),("m3x2",3,2),("m4x2",4,2),("full",1,2)]
  ensureCase (parents.size == labels.length) "parent count"
  let bodies ← rows path "bodies.tsv"
  let mut bx := 0
  let mut bodySamples := 0
  let mut bodyCalls := 0
  let mut bodyBytes := 0
  for row in parents, (label,r,n) in labels do
    ensureCase (row.take 3 == [label, toString r, toString n]) "parent identity"
    let active ← checkParent path row totals batches reductions forest opened
    let m := Packed.mu active
    let lanes := 3 * Packed.groups active * 2^(6-Packed.high active)
    let mut widths := []
    let mut tokens := []
    for level in [:(slots m)+1] do
      let some tree := bodies[bx]? | throw (IO.userError s!"missing body {label}-{level}")
      let c ← treeCase tree
      ensureCase (c.label == "p" ++ label && c.rate == r && c.level == level &&
        c.mu == m && c.lanes == lanes) "parent body plan"
      let (_, _, sizes, parts, _) ← checkTree path c
      widths := widths ++ sizes
      tokens := tokens ++ parts
      bodySamples := bodySamples + c.positions.length
      bodyCalls := bodyCalls + c.leaves + c.nodes
      bx := bx + 1
    let cert := (← IO.FS.readBinFile (path / label / "body")).toList
    let front := (← IO.FS.readBinFile (path / label / "front")).toList
    let suffix := Tokens.pack tokens
    ensureCase (front.length == Packed.front active && cert.length ≤ 530328 &&
      front ++ suffix == cert &&
      Tokens.read widths cert == some (tokens, front)) "packed parent read schedule"
    bodyBytes := bodyBytes + suffix.length
  ensureCase (bx == bodies.size) "body tree count"
  IO.println s!"{bx} body trees, {bodySamples} queries, {bodyCalls} BLAKE3 calls, {bodyBytes} suffix bytes matched"
  IO.println "All 11 recursive v3 cases matched"
