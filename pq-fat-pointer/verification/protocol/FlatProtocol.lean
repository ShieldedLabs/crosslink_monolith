module

public import FlatGoals
public import FlatPublic
public import DisclosedVote
public import Blake3Chunk

/-!
M3 design candidate, flat BLINCS-128 only. A single configuration fixes
both the envelope and the Fiat–Shamir domain. This file specifies a
mathematical system. It makes no production or security claim.
-/

@[expose] public section
namespace FlatProtocol
open FlatSpec FlatContract

def cap : Nat := 1048576

/-- Version, signature suite and profile are one-byte registry identifiers.
    Only the tuple below is enabled. Length is determined after proving. -/
structure Profile where
  version : UInt8
  suite : UInt8
  profile : UInt8
deriving DecidableEq

def Profile.tag (p : Profile) : Bytes :=
  [67, 70, 80, p.version, p.suite, p.profile, 0, 0]

def Profile.config (p : Profile) : Config :=
  ⟨p.version.toNat, p.profile.toNat, [p.suite, p.profile, 0, 0]⟩

def enabledProfile : Profile := ⟨4, 1, 1⟩
def marker : Bytes := enabledProfile.tag
def cfg : Config := enabledProfile.config

theorem Profile.tag_injective : Function.Injective Profile.tag := by
  rintro ⟨a,b,c⟩ ⟨x,y,z⟩ h
  simpa [tag] using h

theorem Profile.config_injective : Function.Injective Profile.config := by
  rintro ⟨a,b,c⟩ ⟨x,y,z⟩ h
  simp [config] at h
  obtain ⟨eq,_,rfl,rfl⟩ := h
  have : a = x := UInt8.toNat_inj.mp eq
  subst x
  rfl

/-- The body carries exactly the declared number of bytes. The cap on the
    complete frame is an additional check before invoking this decoder. -/
abbrev Body := (n : Unsigned 4) × Octets n.val

def encode (b : Body) : Bytes := marker ++ ((unsigned 4 b.1).val ++ b.2.val)

def parse (bs : Bytes) : Option (Body × Bytes) := do
  let rest ← Disclosed.Codec.strip marker bs
  let (n, data) ← (Disclosed.Codec.field (unsigned 4)).read rest
  if h : data.length = n.val then some (⟨n, ⟨data, h⟩⟩, []) else none

theorem roundtrip (b : Body) : parse (encode b) = some (b, []) := by
  rcases b with ⟨n, data⟩
  have read := ((Disclosed.Codec.field (unsigned 4)).law _ n data.val).mpr rfl
  unfold parse encode
  rw [(Disclosed.Codec.strip_iff ..).mpr rfl]
  change (Disclosed.Codec.field (unsigned 4)).read ((unsigned 4 n).val ++ data.val) = _ at read
  simp [read, data.property]

theorem exact_parse {bs rest : Bytes} {b : Body} (h : parse bs = some (b, rest)) :
    bs = encode b ∧ rest = [] := by
  unfold parse at h
  obtain ⟨tail, tag, h⟩ := Option.bind_eq_some_iff.mp h
  obtain ⟨⟨n, data⟩, len, h⟩ := Option.bind_eq_some_iff.mp h
  have a := (Disclosed.Codec.strip_iff ..).mp tag
  have d := ((Disclosed.Codec.field (unsigned 4)).law ..).mp len
  dsimp only at h
  split at h
  · cases h
    exact ⟨a.trans (congrArg (marker ++ ·) d), rfl⟩
  · contradiction

theorem frame_size (b : Body) : (encode b).length = 12 + b.1.val := by
  simp only [encode, List.length_append, (unsigned 4 b.1).property, b.2.property]
  change 8 + (4 + _) = _
  omega

theorem no_suffix (b : Body) {extra : Bytes} (hne : extra ≠ []) :
    parse (encode b ++ extra) = none := by
  rcases b with ⟨n, data⟩
  have read := ((Disclosed.Codec.field (unsigned 4)).law _ n (data.val ++ extra)).mpr rfl
  unfold parse encode
  rw [List.append_assoc, List.append_assoc, (Disclosed.Codec.strip_iff ..).mpr rfl]
  change (Disclosed.Codec.field (unsigned 4)).read ((unsigned 4 n).val ++ (data.val ++ extra)) = _ at read
  simp [read, data.property, hne]

/-- The engine pads to a cube of calls, then stacks three 64-word strips. -/
structure Shape where
  logCalls : Nat
  blockLog : Nat
  groups : Nat
  highLog : Nat
  mu : Nat
  lanes : Nat
deriving Repr

def shape (k : Nat) : Shape :=
  let l := max 10 ((561*k - 1).log2 + 1)
  let b := max 10 (l - 4)
  let g := (561*k + 2^b - 1) / 2^b
  let h := (3*g - 1).log2 + 1
  ⟨l, b, g, h, b + 6 + h, 3*g * 2^(6-h)⟩

/-- Only rate 1. The allowed mu range is checked before interpreting this table. -/
def queries : Nat → List Nat
  | 18 | 19 => [223,56,32]
  | 20 | 21 => [223,56,32,22]
  | 22 | 23 => [224,56,32,23]
  | 24 | 25 => [224,56,32,23,17]
  | 26 => [224,56,32,23,18]
  | 27 => [225,56,32,23,18]
  | 28 | 29 => [225,56,32,23,18,14]
  | 30 => [226,56,32,23,18,14]
  | _ => []

structure Level where
  folds : Nat
  remaining : Nat
  depth : Nat
  count : Nat
  words : Nat
  final : Bool
deriving Repr

def levels (g : Shape) : List Level :=
  let qs := queries g.mu
  qs.zipIdx.map fun (n,i) =>
    let r := g.mu - (6 + 4*i)
    let rate := 1 + 3*i
    ⟨if i = 0 then 6 else 4, r, r + rate, n,
     if i = 0 then g.lanes else 48, i + 1 == qs.length⟩

/-- No sharing of authentication paths is needed for this size estimate. -/
def frontBytes (g : Shape) : Nat :=
  let before := 32 + 24 * (1 + 3*g.logCalls + 28 + 3 + 2 + 16 + 64 +
    2*g.highLog + 64 + 2*g.logCalls + 32 + g.groups)
  before + ((levels g).map fun v => 48*v.folds + 24 +
    if v.final then 24*2^v.remaining + 48*v.remaining else 32 + 24).sum

def maxPathBytes (g : Shape) : Nat :=
  ((levels g).map fun v => v.count * (8*v.words + 32*v.depth)).sum

def estimate (n k : Nat) : Nat :=
  12 + 52*n + 80*k + frontBytes (shape k) + maxPathBytes (shape k)

/- Keyed BLAKE3 with both output halves and a tree for the public seed.
   The M2 application hash only needed single chunks and low halves. -/
namespace Hash
open Blake3Chunk

def key (tag : String) : CV := load 8 ("Crosslink/v3/" ++ tag).toUTF8.toList

def output (cv : CV) (data : FlatSpec.Bytes) (counter flags : Nat) : CV × CV :=
  let start := initial cv (BitVec.ofNat 32 counter) (BitVec.ofNat 32 (counter / 2^32))
    (BitVec.ofNat 32 data.length) (BitVec.ofNat 32 flags)
  let v := rounds 7 start (load 16 data)
  (Vector.ofFn fun i => v[i.val] ^^^ v[i.val+8],
   Vector.ofFn fun i => v[i.val+8] ^^^ cv[i.val])

def chunk (cv : CV) (bs : FlatSpec.Bytes) (counter flags : Nat) : CV × CV :=
  let last := (bs.length - 1) / 64
  let fl := fun i => 16 + if i = 0 then 1 else 0
  let v := (List.range last).foldl (fun a i =>
    (output a ((bs.drop (64*i)).take 64) counter (fl i)).1) cv
  output v (bs.drop (64*last)) counter (flags + 2 + if last = 0 then 1 else 0)

/-- Chunk chaining values never carry ROOT. Only the top output has that flag. -/
def tree (cv : CV) (bs : FlatSpec.Bytes) (start : Nat) (isRoot : Bool) : CV × CV :=
  let chunks := (bs.length - 1)/1024 + 1
  let rootFlag := if isRoot then 8 else 0
  if h : bs.length ≤ 1024 then
    chunk cv bs start (16 + rootFlag)
  else
    let split := 2^((chunks - 1).log2)
    let n := 1024 * split
    let l := (tree cv (bs.take n) start false).1
    let r := (tree cv (bs.drop n) (start + split) false).1
    output cv (write l ++ write r) 0 (20 + rootFlag)
termination_by bs.length
decreasing_by
  all_goals
    simp only [List.length_take, List.length_drop]
    have hn : 0 < split := Nat.pow_pos (by decide)
    have up : split ≤ (bs.length - 1)/1024 := Nat.log2_self_le (by omega)
    unfold split chunks at hn up
    omega

def hash (tag : String) (data : FlatSpec.Bytes) : FlatSpec.Bytes :=
  write (tree (key tag) data 0 true).1

/-- Public framing bytes 0 through 7 are hashed before the first root.
    The BLAKE3 primitive tags (Crosslink/v3/...) are unchanged. -/
def domainInput (tag : FlatSpec.Bytes) : FlatSpec.Bytes :=
  "Crosslink flat WHIR BLAKE3".toUTF8.toList ++ tag

def domain (tag : FlatSpec.Bytes) : FlatSpec.Bytes := hash "domain" (domainInput tag)

def initFor (tag input : FlatSpec.Bytes) : FlatSpec.Bytes :=
  hash "FS/init" (domain tag ++ hash "flat/input" input)

def init := initFor marker

/-- Separation of inputs to BLAKE3. No injectivity of the hash is assumed. -/
theorem domainInput_eq (p q : Profile) :
    domainInput p.tag = domainInput q.tag ↔ p.config = q.config := by
  rw [Profile.config_injective.eq_iff, ← Profile.tag_injective.eq_iff]
  exact ⟨List.append_cancel_left, congrArg (_ ++ ·)⟩
end Hash

/-- A scalar is three little-endian 64-bit limbs in the polynomial basis. -/
abbrev Scalar := Nat
def low (n : Nat) (bs : Bytes) : Nat := RosterSpec.le (bs.take n)

structure Sponge where
  chain : Bytes
  slots : List Bytes := []

def squeeze (s : Sponge) : Scalar × Nat × Sponge :=
  let pad := if s.slots.length % 2 = 0 then List.replicate 32 0 else []
  let (lo, hi) := Hash.chunk (Hash.key "FS/step") (s.chain ++ s.slots.flatten ++ pad) 0 24
  let x := Blake3Chunk.write lo
  let d := low 8 (x.drop 24)
  (low 24 x ^^^ d ^^^ (d <<< 64), d, ⟨Blake3Chunk.write hi, []⟩)

def absorb (s : Sponge) (slot : Bytes) (tag : Nat := 1) : Sponge :=
  let t := if s.slots.length = 4 then (squeeze s).2.2 else s
  { t with slots := t.slots ++ [slot ++ littleEndian 8 tag] }

inductive Event where
  | digest (bytes : Bytes)
  | value (x : Scalar)
  | challenge (x : Scalar)
  | nonce (x : Nat)
  | opening (level : Level) (indices : List Nat) (rows : List Bytes)

structure Cursor where
  front : Bytes
  back : Bytes -- reversed byte order, undone separately for each token
  sponge : Sponge
  events : List Event := []
  ground : Option Scalar := none

abbrev Walk := StateT Cursor Option

def takeFront (n : Nat) : Walk Bytes := do
  let s ← get
  let a := s.front.take n
  guard (a.length == n)
  set { s with front := s.front.drop n }
  return a

def takeBack (n : Nat) : Walk Bytes := do
  let s ← get
  let a := s.back.take n
  guard (a.length == n)
  set { s with back := s.back.drop n }
  return a.reverse

def readRoot : Walk Bytes := do
  let d ← takeFront 32
  let half := fun part => part ++ List.replicate 8 (0 : UInt8)
  modify fun s => { s with
    sponge := absorb (absorb s.sponge (half (d.take 16))) (half (d.drop 16))
    events := .digest d :: s.events }
  return d

def readScalar : Walk Unit := do
  let a ← takeFront 24
  modify fun s => { s with sponge := absorb s.sponge a, events := .value (low 24 a) :: s.events }

def readScalars (n : Nat) : Walk Unit := do
  for _ in [:n] do readScalar

def challenge : Walk Scalar := do
  let s ← get
  let (x, next) := match s.ground with
    | some x => (x, s.sponge)
    | none => let (a, _, t) := squeeze s.sponge; (a,t)
  set { s with sponge := next, ground := none, events := .challenge x :: s.events }
  return x

def draw (n : Nat) : Walk Unit := do
  for _ in [:n] do discard challenge

def grind : Walk Unit := do
  let a ← takeFront 24
  guard (low 24 a < 2^64)
  let s ← get
  let (x,d,t) := squeeze (absorb s.sponge a 4)
  guard (d % 131072 == 0)
  set { s with sponge := t, ground := some x, events := .nonce (low 8 a) :: s.events }

def positions (v : Level) : Walk (List Nat) := do
  guard (v.depth > 0 && v.depth ≤ 64)
  let batch := 192 / v.depth
  let mut result := []
  for _ in [:(v.count + batch - 1)/batch] do
    let x ← challenge
    for i in [:batch] do result := ((x >>> (i*v.depth)) % 2^v.depth) :: result
  return result.reverse.take v.count

/-- Visit known nodes in ascending order. Read the missing sibling of
    each unpaired node exactly once. -/
def parents (nodes : List (Nat × Bytes)) : Walk (List (Nat × Bytes)) := do
  let mut prev : Option Nat := none
  let mut acc := []
  for ((i,node),j) in nodes.zipIdx do
    if prev == some (i/2) then continue
    prev := some (i/2)
    let sibling ← match nodes[j+1]? with
      | some (idx, val) => if idx == (i ^^^ 1) then pure val else takeBack 32
      | none => takeBack 32
    let pair := if i % 2 == 0 then node ++ sibling else sibling ++ node
    acc := (i/2, Hash.hash "WHIR/node" pair) :: acc
  return acc.reverse

def openRows (v : Level) (root : Bytes) (initial : Bool) (qs : List Nat) : Walk Unit := do
  let mut leaves := []
  let mut rows := []
  for q in (qs.mergeSort (· ≤ ·)).eraseDups do
    let row ← takeBack (8*v.words)
    let image := if initial then List.replicate (8*(64-v.words)) 0 ++ row else row
    leaves := (q, Hash.hash "WHIR/leaf" image) :: leaves
    rows := (q,row) :: rows
  let mut nodes := leaves.reverse
  for _ in [:v.depth] do nodes ← parents nodes
  guard (nodes == [(0,root)])
  let answers ← qs.mapM fun i => liftM (rows.lookup i)
  modify fun s => {s with events := .opening v qs answers :: s.events}

def rounds (n width : Nat) : Walk Unit := do
  for _ in [:n] do
    readScalars width
    draw 1

/-- The two cursors are fully determined by the number of selected keys
    and the transcript. No length, query index or challenge is advisory. -/
def schedule (g : Shape) : Walk Unit := do
  let mut root ← readRoot
  draw g.mu
  readScalars 1
  draw (1+g.logCalls)
  rounds g.logCalls 3
  rounds 14 2
  readScalars 3
  draw 4
  readScalars 2
  draw 1
  rounds 8 2
  readScalars 64
  draw 64
  rounds g.highLog 2
  readScalars 64
  draw (g.logCalls + 18)
  rounds g.logCalls 2
  readScalars 32
  draw 5
  readScalars g.groups
  draw 17
  for v in levels g do
    rounds v.folds 2
    if v.final then
      readScalars (2^v.remaining)
      grind
      let qs ← positions v
      openRows v root false qs
      rounds v.remaining 2
    else
      let next ← readRoot
      draw v.remaining
      readScalars 1
      grind
      let qs ← positions v
      draw 1
      openRows v root (v.folds == 6) qs
      root := next

def replay (k : Nat) (seed proof : Bytes) : Option (List Event) := do
  guard (1 ≤ k && k ≤ 1024)
  let g := shape k
  guard (18 ≤ g.mu && g.mu ≤ 30 && g.lanes ≤ 64)
  let n := frontBytes g
  let (_,s) ← (schedule g).run {
    front := proof.take n
    back := (proof.drop n).reverse
    sponge := ⟨seed, []⟩ }
  guard (s.front.isEmpty && s.back.isEmpty && s.ground.isNone)
  return s.events.reverse

def transcript (k : Nat) (input proof : Bytes) : Option (List Event) :=
  replay k (Hash.init input) proof

namespace Algebra
abbrev Point := List Scalar

/-- Binary polynomial arithmetic. The input limbs come from the event log. -/
def kmul (a b : Nat) : Nat :=
  ((List.range 64).foldl (fun (p : Nat × Nat) i =>
    let x := p.1
    let reduced := (x <<< 1) % 2^64 ^^^ (if x.testBit 63 then 27 else 0)
    (reduced, if b.testBit i then p.2 ^^^ x else p.2)) (a,0)).2

def limb (a i : Nat) := (a >>> (64*i)) % 2^64

def mul (a b : Scalar) : Scalar :=
  let p := fun i j => kmul (limb a i) (limb b j)
  let c3 := p 1 2 ^^^ p 2 1
  let c4 := p 2 2
  let x := p 0 0 ^^^ c3
  let y := p 0 1 ^^^ p 1 0 ^^^ c3 ^^^ c4
  let z := p 0 2 ^^^ p 1 1 ^^^ p 2 0 ^^^ c4
  x ^^^ (y <<< 64) ^^^ (z <<< 128)

local infixl:70 " ⊗ " => mul

def sum (xs : Point) : Scalar := xs.foldl (· ^^^ ·) 0
def prod (xs : Point) : Scalar := xs.foldl mul 1
def dot (xs ys : Point) := sum (List.zipWith mul xs ys)
def poly (xs : Point) (t : Scalar) := xs.foldr (fun x y => x ^^^ (t ⊗ y)) 0
def eq (p q : Point) := prod (List.zipWith (fun x y => 1 ^^^ x ^^^ y) p q)
def bits (n i : Nat) : Point := (List.range n).map fun j => if i.testBit j then 1 else 0
def atIndex (p : Point) (i : Nat) := eq p (bits p.length i)
def mle (xs p : Point) := sum (xs.zipIdx.map fun (x,i) => x ⊗ atIndex p i)
def frob (x n : Nat) := (List.range n).foldl (fun t _ => t ⊗ t) x

/-- A linear gate evaluation on the supplied word slices. -/
structure Tables where
  gates : Scalar → Point → Point → Scalar → Array Scalar → Scalar → Scalar
  links : (s : Statement) → Roster s → Bytes → Point → Point → Point →
    Option (Scalar × Vector Scalar 18)

abbrev Read := StateT (List Event) Option
def pop : Read Event := do
  let e :: tail ← get | failure
  set tail
  return e
def value : Read Scalar := do
  let .value x ← pop | failure
  return x
def sample : Read Scalar := do
  let .challenge x ← pop | failure
  return x
def root : Read Unit := do
  let .digest _ ← pop | failure
def many (n : Nat) (a : Read Scalar) : Read Point := (List.range n).mapM fun _ => a

structure Round where
  a : Scalar
  c : Scalar
  t : Scalar
def layer (n : Nat) : Read (List Round) :=
  (List.range n).mapM fun _ => do return ⟨← value, ← value, ← sample⟩
def fold (rs : List Round) (initial : Scalar) :=
  rs.foldl (fun s r => poly [r.a,s ^^^ r.c,r.c] r.t) initial

def compression (tables : Tables) (g : Shape) (active : Nat) : Read (Point × Point) := do
  let rho ← sample
  let selector ← many g.logCalls sample
  let mut claim := 0
  let mut calls := []
  for r in selector do
    let a ← value
    let b ← value
    let c ← value
    guard (claim == (a ^^^ (r ⊗ (b ^^^ c))))
    let t ← sample
    claim := poly [a,b,c] t
    calls := t :: calls
  let callPoint := calls.reverse
  let gates ← layer 14
  let x ← value
  let y ← value
  let z ← value
  guard (fold gates claim == ((x ⊗ y) ^^^ z))
  let mem ← many 4 sample
  let limbs ← many 2 value
  let beta ← sample
  let linear := tables.gates rho (gates.map Round.t) mem beta
  let bias := linear #[] 1
  let weight := sum ((List.range active).map (atIndex callPoint))
  let words ← layer 8
  let p := words.map Round.t
  let slices ← many 64 value
  let start := (weight ⊗ bias) ^^^ poly ([x,y,z] ++ limbs) beta
  let row := (List.range 256).flatMap fun i => slices.map (mul (atIndex p i))
  guard (fold words start == linear row.toArray 0)
  return (p ++ callPoint, slices)

def pack (g : Shape) (p slices : Point) : Read (Point × Point) := do
  let random ← many 64 sample
  let rs ← layer g.highLog
  let q := rs.map Round.t
  let out ← many 64 value
  let coeff := (List.range (3*g.groups)).map fun i =>
    atIndex (p.drop (8+g.blockLog)) (i % g.groups) ⊗ atIndex ((p.drop 6).take 2) (i/g.groups)
  guard (fold rs (dot random slices) == (mle coeff q ⊗ dot random out))
  return (p.take 6 ++ (p.drop 8).take g.blockLog ++ q, out)

def link (tables : Tables) (g : Shape) (s : Statement) (r : Roster s) (hints : Bytes) :
    Read (List (Point × Scalar)) := do
  let selector ← many g.logCalls sample
  let col ← many 18 sample
  let rs ← layer g.logCalls
  let p := (rs.map Round.t).reverse
  let (constant,weights) ← liftM (tables.links s r hints selector col p)
  let last ← many 32 value
  guard (fold rs constant == dot weights.toList (last.take 18))
  let q ← many 5 sample
  let values ← many g.groups value
  guard (mle values (p.drop g.blockLog) == mle last q)
  let base := q ++ [0] ++ p.take g.blockLog
  return values.zipIdx.map fun (v,i) => (base ++ bits g.highLog i,v)

abbrev Weight := Point → Scalar

def ring (p slices random : Point) (alpha : Scalar) (claims : List (Point × Scalar)) :
    Scalar × Weight :=
  let coeff := (random.take 8).zipIdx.flatMap fun (f,i) =>
    (random.drop 8).map fun b => f ⊗ frob b (8*i)
  let phi := fun t => sum (coeff.zipIdx.map fun (c,i) => c ⊗ frob t i)
  let target := poly (slices.map phi) 2
  let basis := fun x => sum (coeff.zipIdx.map fun (c,i) =>
    c ⊗ eq (p.map fun t => frob t i) x)
  (poly (target :: claims.map Prod.snd) alpha, fun x =>
    poly (basis x :: claims.map fun v => eq v.1 x) alpha)

/-- Normalized additive subspace polynomials on the binary basis. -/
def inverse (a : Scalar) : Scalar :=
  (List.range 64).foldl (fun x i => (x ⊗ x) ⊗ (if i == 63 then 1 else a)) 1

def normalizers (n : Nat) : List (Nat × Nat) :=
  let step := fun x b => x ⊗ (x ^^^ b)
  let roots := (List.range n).foldl (fun rs i => rs ++ [rs.foldl step (2^i)]) []
  roots.map fun b => (b,inverse b)

def novel (norm : List (Nat × Nat)) (q : Nat) : Point :=
  (norm.foldl (fun (s : Scalar × Point) (b,r) =>
    (s.1 ⊗ (s.1 ^^^ b), (s.1 ⊗ r) :: s.2)) (q,[])).2.reverse

def column (norm : List (Nat × Nat)) (q : Nat) (p : Point) :=
  prod (List.zipWith (fun x b => 1 ^^^ (x ⊗ (1 ^^^ b))) p (novel norm q))

def evaluate (xs : Point) (norm : List (Nat × Nat)) (q : Nat) :=
  let what := novel norm q
  sum (xs.zipIdx.map fun (x,i) => x ⊗ prod (what.zipIdx.filterMap fun (b,j) =>
    if i.testBit j then some b else none))

def lanes (v : Level) (row : Bytes) : Point :=
  if v.folds == 6 then
    ((List.range v.words).map fun i => low 8 (row.drop (8*i))).reverse ++
      List.replicate (64-v.words) 0
  else (List.range 16).map fun i => low 24 (row.drop (24*i))

def queriesAt (v : Level) (p : Point) : Read (List Nat × Point × Scalar) := do
  let .nonce _ ← pop | failure
  let batch := 192 / v.depth
  discard (many ((v.count+batch-1)/batch) sample)
  let lambda ← if v.final then pure 0 else sample
  let .opening _ qs rows ← pop | failure
  return (qs, rows.map fun row => mle (lanes v row) p, lambda)

def whir (g : Shape) (target : Scalar) (basis : Weight) : Read Unit := do
  let mut claim := target
  let mut point := []
  let mut glue : List Weight := []
  for v in levels g do
    let norm := normalizers v.remaining
    let rs ← layer v.folds
    let p := rs.map Round.t
    claim := fold rs claim
    point := point ++ p
    if v.final then
      let residual ← many (2^v.remaining) value
      let (qs,answers,_) ← queriesAt v p
      guard (answers == qs.map (evaluate residual norm))
      let tail ← layer v.remaining
      let x := tail.map Round.t
      let full := point ++ x
      let weight := basis (full.drop 6 ++ full.take 6) ^^^ sum (glue.map (· full))
      guard (fold tail claim == (weight ⊗ mle residual x))
      return
    root
    let z ← many v.remaining sample
    let ood ← value
    let (qs,answers,t) ← queriesAt v p
    claim := claim ^^^ (t ⊗ (ood ^^^ (t ⊗ poly answers t)))
    let start := point.length
    let extra := fun (full : Point) =>
      let x := full.drop start
      t ⊗ (eq z x ^^^ (t ⊗ poly (qs.map (column norm · x)) t))
    glue := extra :: glue
  failure

def equations (tables : Tables) (g : Shape) (s : Statement) (r : Roster s) (hints : Bytes) :
    Read Unit := do
  root
  let z ← many g.mu sample
  let ood ← value
  let (q,raw) ← compression tables g (561*s.signers.card)
  let (p,slices) ← pack g q raw
  let claims ← link tables g s r hints
  let random ← many 16 sample
  let alpha ← sample
  let (target,basis) := ring p slices random alpha (claims ++ [(z,ood)])
  whir g target basis
end Algebra

namespace Algebra
local infixl:70 " ⊗ " => mul

def eqTable (p : Point) : Array Scalar :=
  (p.foldl (fun es x => es.map (mul (1 ^^^ x)) ++ es.map (mul x)) [1]).toArray

abbrev Word := Array Scalar
abbrev Gate := Scalar × Scalar × Scalar

/-- Extend addition linearly using the separately committed carry outputs. -/
def adder (row : Array Scalar) (x y : Word) (acc : Array Gate) : Word × Array Gate := Id.run do
  let mut gs := acc
  let mut cin := 0
  let mut out := #[]
  for i in [:32] do
    let cout := row[1152 + gs.size]?.getD 0
    let a := x[i]?.getD 0 ^^^ cin
    let b := y[i]?.getD 0
    gs := gs.push (a, b ^^^ cin, cin ^^^ cout)
    out := out.push (a ^^^ b)
    cin := cout
  return (out,gs)

def mix (x y : Word) (rot : Nat) : Word :=
  Array.ofFn fun i : Fin 32 =>
    let j := (i.val + rot) % 32
    x[j]?.getD 0 ^^^ y[j]?.getD 0

def circuit (row : Array Scalar) (one : Scalar) : Array Gate := Id.run do
  let word := fun i => Array.ofFn fun j : Fin 32 => row[32*i+j.val]?.getD 0
  let mut m := Array.ofFn fun i : Fin 16 => word (i.val+8)
  let mut s := Array.ofFn fun i : Fin 16 =>
    if i.val < 8 then word i.val else if i.val ≥ 12 then word (i.val+12)
    else Array.ofFn fun j : Fin 32 =>
      if (Blake3Chunk.iv.toArray[i.val-8]?.getD 0).toNat.testBit j.val then one else 0
  let mut gs := #[]
  for _ in [:7] do
    for pass in [:2] do
      for a in [:4] do
        let b := 4 + (a + pass) % 4
        let c := 8 + (a + 2*pass) % 4
        let d := 12 + (a + 3*pass) % 4
        for (j,rd,rb) in [(0,16,12),(1,8,7)] do
          let (ab,g₁) := adder row (s[a]?.getD #[]) (s[b]?.getD #[]) gs
          let (va,g₂) := adder row ab (m[8*pass+2*a+j]?.getD #[]) g₁
          let vd := mix (s[d]?.getD #[]) va rd
          let (vc,g₃) := adder row (s[c]?.getD #[]) vd g₂
          let vb := mix (s[b]?.getD #[]) vc rb
          gs := g₃
          s := (((s.setIfInBounds a va).setIfInBounds b vb).setIfInBounds c vc).setIfInBounds d vd
    m := #[2,6,3,10,7,0,4,13,1,11,12,5,9,14,15,8].map fun i => m[i]?.getD #[]
  for i in [:8] do
    let ans := mix (s[i]?.getD #[]) (s[i+8]?.getD #[]) 0
    for z in mix ans (word (28+i)) 0 do gs := gs.push (0,0,z)
  return gs

def gateMap (rho : Scalar) (p mem : Point) (beta : Scalar) (row : Array Scalar)
    (one : Scalar) : Scalar := Id.run do
  let e := eqTable p
  let b2 := beta ⊗ beta
  let mut power := 1
  let mut total := 0
  for ((x,y,z),i) in (circuit row one).zipIdx do
    let w := (power ⊗ (x ^^^ (b2 ⊗ z))) ^^^ (beta ⊗ y)
    total := total ^^^ (e[i]?.getD 0 ⊗ w)
    power := power ⊗ rho
  for i in [:18] do
    let limbValue := poly (row.extract (64*i) (64*(i+1))).toList 2
    let factor := b2 ⊗ beta ⊗ (if i % 2 == 0 then 1 else beta)
    total := total ^^^ (atIndex mem (i/2) ⊗ factor ⊗ limbValue)
  return total

inductive Source where
  | literal (word : Nat)
  | output (call limb : Nat)

structure Assignment where
  call : Nat
  col : Nat
  src : Source

structure Plan where
  count : Nat := 0
  rules : List Assignment := []

abbrev Build := StateM Plan
def assign (i j : Nat) (src : Source) : Build Unit :=
  modify fun u => {u with rules := ⟨i,j,src⟩ :: u.rules}

def fix (i j n : Nat) (bs : Bytes) : Build Unit := do
  for a in [:n] do assign i (j+a) (.literal (low 8 (bs.drop (8*a))))

def copy (i j n source : Nat) : Build Unit := do
  for a in [:n] do assign i (j+a) (.output source a)

def call (key : Bytes) (counter len : Nat) : Build Nat := do
  let i := (← get).count
  modify fun u => {u with count := i+1}
  if i != 2 then fix i 0 4 key
  for j in [4+len/8:12] do assign i j (.literal 0)
  assign i 12 (.literal counter)
  assign i 13 (.literal (len + 27*2^32))
  return i

def path (key : Bytes) (prev index base shift height : Nat) : Build Nat := do
  let mut node := prev
  for h in [1:height+1] do
    let i ← call key (base + h*2^shift + (index >>> h)) 32
    copy i (if index.testBit (h-1) then 6 else 4) 2 node
    node := i
  return node

def quad (key : Bytes) (nodes : List (Option Nat)) (base shift depth : Nat) : Build Nat := do
  let mut children := nodes
  for level in [:depth] do
    let mut parents := []
    for j in [:children.length/4] do
      let i ← call key (base + level*2^shift + j) 64
      for k in [:4] do
        if let some prev := children[4*j+k]?.join then copy i (4+2*k) 2 prev
      parents := some i :: parents
    children := parents.reverse
  return children.head?.join.getD 0

def signature (id pk hints : Bytes) : Build Unit := do
  let msg ← call id 0 48
  fix msg 4 6 pk
  let salt ← call pk (2^54) 32
  let inner ← call pk 0 32
  copy inner 0 4 salt
  copy inner 4 4 msg
  let digest ← call pk (2*2^54) 32
  copy digest 4 4 inner
  fix digest 14 4 hints
  let packed := low 32 hints
  let ht := (packed >>> 176) % 2^30
  let mut roots := []
  for t in [:16] do
    let idx := (packed >>> (11*t)) % 2048
    let leaf ← call pk (5*2^54 + ht*2^15 + t*2^11 + idx) 16
    let r ← path pk leaf idx (6*2^54 + ht*2^19 + t*2^15) 11 11
    roots := some r :: roots
  let mut node ← quad pk roots.reverse (7*2^54 + ht*16) 2 2
  let mut tree := ht
  for (height,l) in [8,8,14].zipIdx do
    let data := (hints.drop (32+16*l)).take 16
    fix node 14 2 data
    let leaf := tree % 2^height
    tree := tree >>> height
    let mut heads := []
    for (d,c) in (FatPointer.Wots.digits (low 16 data)).zipIdx do
      let mut prev := none
      for step in [4-d:4] do
        let i ← call pk (9*2^54 + l*2^44 + tree*2^22 + leaf*256 + c*4 + step) 16
        if let some j := prev then copy i 4 2 j
        prev := some i
      heads := prev :: heads
    node ← quad pk heads.reverse (10*2^54 + l*2^42 + tree*2^20 + leaf*64) 4 3
    node ← path pk node leaf (11*2^54 + l*2^40 + tree*2^18) 14 height
  fix node 14 2 (pk.drop 32)

def colIx (n : Nat) : Option (Fin 18) := if h : n < 18 then some ⟨n,h⟩ else none

def linkMap (s : Statement) (r : Roster s) (hints : Bytes) (selector col p : Point) :
    Option (Scalar × Vector Scalar 18) := do
  let rand := eqTable selector
  let e := eqTable p
  let mut weights := Vector.replicate 18 (0 : Nat)
  let mut constant := 0
  let selected := (List.finRange s.seats.val).filter fun i => s.selected i.val
  for (i,k) in selected.zipIdx do
    let plan := ((signature s.vote.identity.val (r i).key.val
      ((hints.drop (80*k)).take 80)).run {}).2
    guard (plan.count == 561)
    let mut seen := Array.replicate 561 (0 : Nat)
    for a in plan.rules do
      let bitsSeen ← seen[a.call]?
      guard (!bitsSeen.testBit a.col)
      seen := seen.setIfInBounds a.call (bitsSeen + 2^a.col)
      let j ← colIx a.col
      let row := 561*k+a.call
      let w := (← rand[row]?) ⊗ (← col[a.col]?)
      weights := weights.set j (weights.get j ^^^ (w ⊗ (← e[row]?)))
      match a.src with
      | .literal x => constant := constant ^^^ (w ⊗ x)
      | .output prev limb =>
        let out ← colIx (14+limb)
        weights := weights.set out (weights.get out ^^^ (w ⊗ (← e[561*k+prev]?)))
  return (constant, weights)

def tables : Tables := ⟨gateMap,linkMap⟩
end Algebra

def calls (s : Statement) (w : Witness s) : List HashTranscript.Call :=
  (HashTranscript.Plan.table (FlatTrace.slot s w s.vote.identity)).calls

theorem call_count (s : Statement) (w : Witness s) (h : ValidFatPointer s w) :
    (calls s w).length = 561 * s.signers.card :=
  FlatTrace.signature_cost s w h s.vote.identity

def hints (cs : List HashTranscript.Call) (k : Nat) : Option Bytes := do
  let a := cs.toArray
  let mut bs := []
  for j in [:k] do
    for (i,n) in [(3,32),(200,16),(318,16),(436,16)] do
      let c ← a[561*j+i]?
      bs := (ApplicationHash.digestBytes c.output).take n :: bs
  return bs.reverse.flatten

def frame (payload : Bytes) : Option Body :=
  if h : payload.length < 256^4 then some ⟨⟨payload.length,h⟩,⟨payload,rfl⟩⟩ else none

def checks (s : Statement) (b : Body) : Prop :=
  ∃ (r : Roster s) (hs tail : Bytes) (events : List Event),
    Admissible s r ∧ rosterDigest r = s.rosterRoot ∧
    hs.length = 80*s.signers.card ∧ b.2.val = rosterBytes r ++ hs ++ tail ∧
    transcript s.signers.card (s.encode ++ (rosterBytes r ++ hs)) tail = some events ∧
    (Algebra.equations Algebra.tables (shape s.signers.card) s r hs).run events = some ((),[])

/-- The emitter has the ordered compression calls and public prefix. It
    has no access to the verifier or an accepting-proof oracle. -/
abbrev Emit := (s : Statement) → Roster s → Bytes → List HashTranscript.Call → Option Bytes

def make (emit : Emit) (c : Config) (s : Statement) (w : Witness s) : Option Body := do
  guard (c == cfg && checkWitness s w)
  let cs := calls s w
  let hs ← hints cs s.signers.card
  let out ← emit s w.roster hs cs
  let body ← frame (rosterBytes w.roster ++ hs ++ out)
  guard (12 + body.1.val ≤ cap)
  return body

noncomputable def system (emit : Emit) : FlatContract.System where
  Body := Body
  enabled c := c = cfg
  limit _ := cap
  encode := encode
  parse := parse
  config _ := cfg
  checks _ := checks
  generate c s w := PMF.pure (make emit c s w)

theorem format (emit : Emit) : Format (system emit) := by
  refine ⟨⟨cfg,rfl⟩, fun _ _ => ?_, roundtrip, ?_⟩
  · change 0 < cap ∧ cap ≤ 1048576
    decide
  · intro p b rest h
    obtain ⟨e,rfl⟩ := exact_parse h
    rw [List.append_nil]
    exact e

theorem accepts (emit : Emit) (c : Config) (r : Request) :
    Accepts (system emit) c r ↔ c = cfg ∧ r.proof.length ≤ cap ∧
    ∃ s b, r.statement = Statement.encode s ∧ Eligible s ∧ r.proof = encode b ∧ checks s b := by
  rw [accepts_iff]
  constructor
  · rintro ⟨on,size,s,b,st,ok,_,bytes,_,valid⟩
    exact ⟨on,size,s,b,st,ok,bytes,valid⟩
  · rintro ⟨rfl,size,s,b,st,ok,bytes,valid⟩
    exact ⟨rfl,size,s,b,st,ok,bytes ▸ roundtrip b,bytes,rfl,valid⟩

theorem independent (f g : Emit) (c : Config) (r : Request) :
    Accepts (system f) c r ↔ Accepts (system g) c r := by rw [accepts, accepts]

/-- Reduce the M2 goal to a totality and equation obligation for each
    valid input. Failure to find a nonce counts as failure to generate. -/
theorem perfect (emit : Emit) :
    Complete (system emit) cfg 0 ↔
    ∀ (s : Statement) (w : Witness s), ValidFatPointer s w →
      ∃ b, make emit cfg s w = some b ∧ 12 + b.1.val ≤ cap ∧ checks s b := by
  rw [perfect_iff]
  have supp (s : Statement) (w : Witness s) :
      (proveBytes (system emit) cfg s w).support =
      {Option.map encode (make emit cfg s w)} := by
    simp [proveBytes, system]
  simp only [supp, Set.mem_singleton_iff, forall_eq]
  constructor
  · intro h s w ok
    specialize h s w ok
    cases e : make emit cfg s w with
    | none => simp [e, Successful] at h
    | some b =>
      rw [e] at h
      change Accepts (system emit) cfg ⟨s.encode,encode b⟩ at h
      obtain ⟨_,size,t,d,st,_,bytes,valid⟩ := (accepts ..).mp h
      have same : some (b, ([] : Bytes)) = some (d, []) :=
        (roundtrip b).symm.trans ((congrArg parse bytes).trans (roundtrip d))
      cases same
      cases Statement.encode_injective st
      exact ⟨b,rfl,(frame_size b) ▸ show (encode b).length ≤ cap from size,valid⟩
  · intro h s w ok
    obtain ⟨b,e,size,valid⟩ := h s w ok
    rw [e]
    exact (accepts emit cfg ⟨s.encode,encode b⟩).mpr
      ⟨rfl, (frame_size b).symm ▸ size, s,b,rfl,eligible_of_valid ok,rfl,valid⟩

/- Dense mathematical generator. Enumerating cubes, basis vectors and
   codewords is intentional. This is not a practical proving algorithm. -/
namespace Honest
open FlatProtocol.Algebra
local infixl:70 " ⊗ " => Algebra.mul

structure Writer where
  sponge : Sponge
  front : Bytes := []
  back : Bytes := []

abbrev Send := StateT Writer Option

def scalar (x : Scalar) : Send Unit := do
  guard (x < 2^192)
  let bs := littleEndian 24 x
  modify fun w => {w with sponge := absorb w.sponge bs, front := w.front ++ bs}

def sendRoot (d : Bytes) : Send Unit := do
  guard (d.length == 32)
  let half := fun xs => xs ++ List.replicate 8 (0 : UInt8)
  modify fun w => {w with front := w.front ++ d,
                           sponge := absorb (absorb w.sponge (half (d.take 16))) (half (d.drop 16))}

def coin : Send Scalar := do
  let w ← get
  let (x,_,s) := squeeze w.sponge
  set {w with sponge := s}
  return x

def coins (n : Nat) : Send Point := (List.range n).mapM fun _ => coin

def nonceStep (s : Sponge) (n : Nat) :=
  squeeze (absorb s (littleEndian 24 n) 4)

/-- A finite search with an explicit failure case. The mathematical
    generator must account for this case even on a valid witness. -/
def first (p : Nat → Bool) (start : Nat) : Nat → Option Nat
  | 0 => none
  | count+1 => if p start then some start else first p (start+1) count

def hit (s : Sponge) (n : Nat) : Bool := (nonceStep s n).2.1 % 131072 == 0

def nonce (s : Sponge) : Option Nat := first (hit s) 0 (2^64)

def sampleRows (v : Level) : Send (List Nat) := do
  let w ← get
  let n ← liftM (nonce w.sponge)
  let (x,_,s) := nonceStep w.sponge n
  let (qs,c) ← liftM ((positions v).run {front := [], back := [], sponge := s, ground := some x})
  guard c.ground.isNone
  set {w with sponge := c.sponge, front := w.front ++ littleEndian 24 n}
  return qs

def cube (n : Nat) : List Point := (List.range (2^n)).map (bits n)

/-- Coefficients of degree at most two by evaluation at 0, 1 and X.
    In the binary basis X² + X is represented by the word 6. -/
def quadratic (f : Scalar → Scalar) : Point :=
  let a := f 0
  let bc := f 1 ^^^ a
  let c := (f 2 ^^^ a ^^^ (2 ⊗ bc)) ⊗ inverse 6
  [a,bc ^^^ c,c]

/-- When a selector is present, factor out its current coordinate and
    weight only the suffix still to be summed. -/
def reduce (n : Nat) (f : Weight) (sel : Option Point := none) : Send Point := do
  let mut p := []
  for i in [:n] do
    let summand := fun t suffix =>
      let w := match sel with
        | none => 1
        | some r => Algebra.eq (r.drop (i+1)) suffix
      w ⊗ f (p ++ t :: suffix)
    let message := quadratic fun t => sum ((cube (n-i-1)).map (summand t))
    for (x,j) in message.zipIdx do
      if sel.isSome || j != 1 then scalar x
    p := p ++ [← coin]
  return p

def rowBits (c : HashTranscript.Call) : Point :=
  let words := c.input.key.toList ++ c.input.message.toList ++ c.input.control.toList ++
    c.output.toList ++ c.fill.carry
  words.flatMap (fun x => bits 32 x.toNat)

def traceRow (c : HashTranscript.Call) : Point :=
  rowBits c ++ List.replicate (16384-372*32) 0

abbrev Matrix := List Point

def folded (rows : Matrix) (p : Point) : Point :=
  (List.range 16384).map fun j => mle (rows.map fun r => r.getD j 0) p

def active (rows : Matrix) (p : Point) := mle (List.replicate rows.length 1) p

def stackBit (rows : Matrix) (stride i j : Nat) : Scalar :=
  let row := rows.getD ((i/64) % stride) []
  row.getD (4096*(i/(64*stride)) + 64*(i%64) + j) 0

def stack (g : Shape) (rows : Matrix) (p : Point) : Point :=
  let stride := g.groups * 2^g.blockLog
  (List.range 64).map fun j =>
    mle ((List.range (3*stride*64)).map fun i => stackBit rows stride i j) p

def packed (g : Shape) (rows : Matrix) (p : Point) := poly (stack g rows p) 2

def wordAt (row p : Point) : Point :=
  (List.range 64).map fun j => mle ((List.range 256).map fun i => row.getD (64*i+j) 0) p

def compress (g : Shape) (rows : Matrix) : Send (Point × Point) := do
  let rho ← coin
  let selector ← coins g.logCalls
  let gates := fun p => (circuit (folded rows p).toArray (active rows p)).toList
  let objective := fun p => poly ((gates p).map fun (x,y,z) => (x ⊗ y) ^^^ z) rho
  let p ← reduce g.logCalls objective (some selector)
  let data := folded rows p
  let weighted := (gates p).zipIdx.map fun ((x,y,z),i) =>
    let w := (List.range i).foldl (fun a _ => a ⊗ rho) 1
    (w ⊗ x,y,w ⊗ z)
  let xyz := fun t =>
    (mle (weighted.map Prod.fst) t, mle (weighted.map (·.2.1)) t, mle (weighted.map (·.2.2)) t)
  let q ← reduce 14 fun t => let (x,y,z) := xyz t; (x ⊗ y) ^^^ z
  let (x,y,z) := xyz q
  for v in [x,y,z] do scalar v
  let mem ← coins 4
  for j in [:2] do
    scalar (mle ((List.range 9).map fun i => poly ((data.drop (128*i+64*j)).take 64) 2) mem)
  let beta ← coin
  let linear := gateMap rho q mem beta
  let coeff := (List.range 16384).map fun i =>
    linear ((Array.replicate 16384 0).setIfInBounds i 1) 0
  let w ← reduce 8 fun t => dot (wordAt coeff t) (wordAt data t)
  let slices := wordAt data w
  for v in slices do scalar v
  let rand ← coins 64
  let lowPoint := w.take 6 ++ p.take g.blockLog
  let weights := (List.range (3*g.groups)).map fun i =>
    atIndex (p.drop g.blockLog) (i % g.groups) ⊗ atIndex (w.drop 6) (i/g.groups)
  let high ← reduce g.highLog fun t => mle weights t ⊗ dot rand (stack g rows (lowPoint ++ t))
  let out := stack g rows (lowPoint ++ high)
  for v in out do scalar v
  return (lowPoint ++ high,out)

def wiring (g : Shape) (rows : Matrix) (s : Statement) (r : Roster s) (hs : Bytes) :
    Send (List (Point × Scalar)) := do
  let selector ← coins g.logCalls
  let col ← coins 18
  let weights := linkMap s r hs selector col
  guard ((weights (List.replicate g.logCalls 0)).isSome)
  let io := fun p => (List.range 32).map fun i => poly (((folded rows p).drop (64*i)).take 64) 2
  let rev ← reduce g.logCalls fun t =>
    match weights t.reverse with
    | none => 0
    | some (_,ws) => dot ws.toList ((io t.reverse).take 18)
  let p := rev.reverse
  for x in io p do scalar x
  let words ← coins 5
  let mut claims := []
  for i in [:g.groups] do
    let q := words ++ [0] ++ p.take g.blockLog ++ bits g.highLog i
    let x := packed g rows q
    scalar x
    claims := (q,x) :: claims
  return claims.reverse

/-- At the first level the six lane bits have already been moved to
    the front. Deeper levels use four low bits directly. -/
def oracle (v : Level) (f : Weight) (q : Nat) : Bytes :=
  let norm := normalizers v.remaining
  let values := (cube v.folds).map fun p =>
    evaluate ((cube v.remaining).map fun r => f (p ++ r)) norm q
  if v.folds == 6 then (values.take v.words).reverse.flatMap (littleEndian 8)
  else values.flatMap (littleEndian 24)

def node (v : Level) (f : Weight) : Nat → Nat → Bytes
  | 0, i =>
    let pad := if v.folds == 6 then 8*(64-v.words) else 0
    Hash.hash "WHIR/leaf" (List.replicate pad 0 ++ oracle v f i)
  | h+1, i => Hash.hash "WHIR/node" (node v f h (2*i) ++ node v f h (2*i+1))

def authenticate (v : Level) (f : Weight) (qs : List Nat) : Send Unit := do
  let mut known := (qs.mergeSort (· ≤ ·)).eraseDups
  let mut tokens := (known.map (oracle v f)).reverse
  for h in [:v.depth] do
    for i in known do
      let j := i ^^^ 1
      if !known.contains j then tokens := node v f h j :: tokens
    known := (known.map (· / 2)).eraseDups
  modify fun w => {w with back := tokens.flatten ++ w.back}

def rotate (p : Point) := p.drop 6 ++ p.take 6

def opening (g : Shape) (initial basis : Weight) : Send Unit := do
  let schedule := levels g
  let mut f := initial
  let mut w := fun p => basis (rotate p)
  for (v,i) in schedule.zipIdx do
    let p ← reduce v.folds fun t =>
      sum ((cube v.remaining).map fun x => f (t ++ x) ⊗ w (t ++ x))
    let next := fun x => f (p ++ x)
    let prior := fun x => w (p ++ x)
    if v.final then
      for x in cube v.remaining do scalar (next x)
      let qs ← sampleRows v
      authenticate v f qs
      discard (reduce v.remaining fun x => next x ⊗ prior x)
      return
    let level ← liftM schedule[i+1]?
    sendRoot (node level next level.depth 0)
    let z ← coins v.remaining
    scalar (next z)
    let qs ← sampleRows v
    let t ← coin
    authenticate v f qs
    let norm := normalizers v.remaining
    w := fun x => prior x ^^^ (t ⊗ (Algebra.eq z x ^^^ (t ⊗ poly (qs.map (column norm · x)) t)))
    f := next
  failure

def messages (g : Shape) (rows : Matrix) (s : Statement) (r : Roster s) (hs : Bytes) :
    Send Unit := do
  let first ← liftM (levels g).head?
  let initial := fun p => packed g rows (rotate p)
  sendRoot (node first initial first.depth 0)
  let z ← coins g.mu
  let ood := packed g rows z
  scalar ood
  let (p,slices) ← compress g rows
  let claims ← wiring g rows s r hs
  let random ← coins 16
  let alpha ← coin
  let (_,basis) := ring p slices random alpha (claims ++ [(z,ood)])
  opening g initial basis

def emit : Emit := fun s r hs cs => do
  let init := Hash.init (s.encode ++ (rosterBytes r ++ hs))
  let (_,w) ← (messages (shape s.signers.card) (cs.map traceRow) s r hs).run {sponge := ⟨init,[]⟩}
  return w.front ++ w.back

end Honest

noncomputable def candidate := system Honest.emit

theorem candidate_format : Format candidate := format Honest.emit

theorem candidate_perfect_iff : Complete candidate cfg 0 ↔
    ∀ (s : Statement) (w : Witness s), ValidFatPointer s w →
      ∃ b, make Honest.emit cfg s w = some b ∧ 12 + b.1.val ≤ cap ∧ checks s b :=
  perfect Honest.emit


/-- Every accepted frame selects the caller's configuration. The verifier
    replays the same actual eight bytes the caller sees at the start. -/
theorem accepted_profile {c : Config} {r : Request} (ok : Accepts candidate c r) :
    c = cfg ∧ r.proof.take 8 = marker ∧
    (∀ p : Profile, Hash.domainInput (r.proof.take 8) = Hash.domainInput p.tag ↔ c = p.config) ∧
    ∃ (s : Statement) (rows : Roster s) (hs tail : Bytes) (events : List Event),
      r.statement = s.encode ∧ r.proof.drop 12 = rosterBytes rows ++ hs ++ tail ∧
      replay s.signers.card
        (Hash.initFor (r.proof.take 8) (r.statement ++ (rosterBytes rows ++ hs))) tail = some events ∧
      (Algebra.equations Algebra.tables (shape s.signers.card) s rows hs).run events = some ((),[]) := by
  obtain ⟨hc,_,s,b,st,_,wire,rows,hs,tail,events,_,_,_,parts,run,eqs⟩ :=
    (accepts Honest.emit ..).mp ok
  have tag : r.proof.take 8 = marker := by rw [wire]; rfl
  refine ⟨hc,tag,?_,s,rows,hs,tail,events,st,?_,?_,eqs⟩
  · intro p
    rw [tag,hc]
    exact Hash.domainInput_eq enabledProfile p
  · rw [wire]
    unfold encode
    rw [← List.append_assoc]
    have size : (marker ++ (unsigned 4 b.fst).val).length = 12 := by
      rw [List.length_append, (unsigned 4 b.fst).property]
      rfl
    rw [← size, List.drop_left]
    exact parts
  · rw [tag,st]
    exact run


/-- The caller can pin the expected vote and chain commitment while leaving
    the bitmap to the aggregator. Read the very statement passed to Accepts. -/
def Delivered (ctx : Caller) (c : Config) (r : Request) : Prop :=
  (∃ s, ctx.read r.statement = some s) ∧ Accepts candidate c r

theorem pinned_admission {ctx : Caller} {c : Config} {r : Request}
    (ok : Delivered ctx c r) :
    ∃ s : Statement, r.statement = s.encode ∧ ctx.Matches s ∧ Eligible s ∧
      ∃! rows : Roster s,
        (r.proof.drop 12).take (52*s.seats.val) = rosterBytes rows ∧
        rosterDigest rows = ctx.rosterRoot ∧ Admissible s rows := by
  obtain ⟨⟨s,pinned⟩,accepted⟩ := ok
  obtain ⟨bytes,header,signers,pins⟩ := (ctx.read_iff s _).mp pinned
  obtain ⟨_,_,t,b,st,_,wire,rows,hs,tail,_,adm,digest,_,parts,_⟩ :=
    (accepts Honest.emit ..).mp accepted
  cases Statement.encode_injective (st.symm.trans bytes)
  have payload : r.proof.drop 12 = b.2.val := by
    rw [wire,encode,← List.append_assoc]
    have size : (marker ++ (unsigned 4 b.fst).val).length = 12 := by
      rw [List.length_append, (unsigned 4 b.fst).property]
      rfl
    rw [← size, List.drop_left]
  have actual : (r.proof.drop 12).take (52*s.seats.val) = rosterBytes rows := by
    rw [payload, parts, List.append_assoc, ← roster_length s rows, List.take_left]
  refine ⟨s,bytes,pins,⟨header,signers⟩,rows,⟨actual,digest.trans pins.2.2.1,adm⟩,?_⟩
  intro other h
  have eq := h.1.symm.trans actual
  exact (roster_unique s (xs := []) (ys := []) (by rw [eq])).1

private theorem table_calls {α : Type} {n : Nat} (f : Fin n → HashTranscript.Plan α) :
    (HashTranscript.Plan.table f).calls = (List.finRange n).flatMap fun i => (f i).calls := by
  induction n with
  | zero => simp [HashTranscript.Plan.table, HashTranscript.Plan.calls]
  | succ n ih =>
    rw [HashTranscript.Plan.table, HashTranscript.Plan.calls_bind, HashTranscript.Plan.map,
        HashTranscript.Plan.calls_bind, ih, List.finRange_succ]
    simp [HashTranscript.Plan.calls, List.flatMap_map]

/-- A sparse bitmap chooses whole blocks in increasing position order.
    An unselected row contributes no compression requests. -/
theorem calls_ordered (s : Statement) (w : Witness s) (ok : ValidFatPointer s w) :
    calls s w = ((List.finRange s.seats.val).filter fun i => s.selected i.val).flatMap
      (fun i => (FlatTrace.slot s w s.vote.identity i).calls) := by
  rw [calls, table_calls]
  suffices ∀ xs : List (Fin s.seats.val),
      (xs.flatMap fun i => (FlatTrace.slot s w s.vote.identity i).calls) =
      (xs.filter fun i => s.selected i.val).flatMap
        (fun i => (FlatTrace.slot s w s.vote.identity i).calls) from this _
  intro xs
  induction xs with
  | nil => rfl
  | cons i xs ih =>
    cases sel : s.selected i.val with
    | true => simp [sel, ih]
    | false =>
      have miss : i ∉ s.signers := by simp [Statement.signers, sel]
      have absent : w.signatureAt i = none := by
        rw [ok.selected_iff] at miss
        cases e : w.signatureAt i <;> simp_all
      rw [List.flatMap_cons, ih]
      simp [sel, FlatTrace.slot, absent, HashTranscript.Plan.calls]

theorem selected_block (s : Statement) (w : Witness s) (ok : ValidFatPointer s w)
    (i : Fin s.seats.val) (selected : s.selected i.val = true) :
    ∃ σ, w.signatureAt i = some σ ∧ Signed s.vote (w.roster i).key σ ∧
      (FlatTrace.slot s w s.vote.identity i).calls =
        (SignatureTrace.program s.vote.identity (w.roster i).key σ).calls ∧
      (FlatTrace.slot s w s.vote.identity i).calls.length = 561 := by
  obtain ⟨σ,found,signed⟩ := ok.signed i (by simp [Statement.signers, selected])
  refine ⟨σ,found,signed,?_⟩
  simp only [FlatTrace.slot, found, HashTranscript.Plan.map, HashTranscript.Plan.calls_bind,
    HashTranscript.Plan.calls, List.append_nil, true_and]
  exact SignatureTrace.cost ..

theorem row_width (c : HashTranscript.Call) :
    (Honest.rowBits c).length = 372*32 := by
  have width (xs : List FatPointer.Blake3.Word) :
      (xs.flatMap fun x => Algebra.bits 32 x.toNat).length = xs.length * 32 := by
    induction xs with
    | nil => rfl
    | cons x xs ih =>
      rw [List.flatMap_cons,List.length_append,ih,List.length_cons,Nat.succ_mul,Nat.add_comm]
      simp [Algebra.bits]
  rw [Honest.rowBits,width]
  simp only [List.length_append, HashTranscript.Call.fill, FatPointer.Blake3.carries_length,
    Vector.length_toList]

theorem trace_padding (c : HashTranscript.Call) :
    (Honest.traceRow c).length = 16384 ∧
    (Honest.traceRow c).drop (372*32) = List.replicate 4480 0 := by
  constructor
  · rw [Honest.traceRow,List.length_append,row_width,List.length_replicate]
  · rw [Honest.traceRow, ← row_width c, List.drop_left, row_width]

/-- Slots after the last real call in a strip contribute zero to
    every lane, including a partially occupied final group. -/
theorem unused_stack_bit (cs : List HashTranscript.Call) (stride i j : Nat)
    (outside : cs.length ≤ (i/64) % stride) :
    Honest.stackBit (cs.map Honest.traceRow) stride i j = 0 := by
  simp [Honest.stackBit, List.getD_eq_getElem?_getD, List.getElem?_eq_none outside]

theorem stride_covers (k : Nat) :
    561*k ≤ (shape k).groups * 2^(shape k).blockLog := by
  let b := 2^(shape k).blockLog
  have hb : 0 < b := Nat.pow_pos (by decide)
  change 561*k ≤ ((561*k + b - 1) / b) * b
  have := Nat.mod_add_div (561*k + b - 1) b
  have := Nat.mod_lt (561*k + b - 1) hb
  rw [Nat.mul_comm _ b]
  omega


/-- Roster bytes, hints, proof tail and event sequence are all unique
    for fixed statement and payload. This is a parsing property. -/
theorem unique_replay (s : Statement) (b : Body)
    {r₁ r₂ : Roster s} {h₁ h₂ t₁ t₂ : Bytes} {e₁ e₂ : List Event}
    (l₁ : h₁.length = 80*s.signers.card) (l₂ : h₂.length = 80*s.signers.card)
    (p₁ : b.2.val = rosterBytes r₁ ++ h₁ ++ t₁)
    (p₂ : b.2.val = rosterBytes r₂ ++ h₂ ++ t₂)
    (run₁ : transcript s.signers.card (s.encode ++ (rosterBytes r₁ ++ h₁)) t₁ = some e₁)
    (run₂ : transcript s.signers.card (s.encode ++ (rosterBytes r₂ ++ h₂)) t₂ = some e₂) :
    r₁ = r₂ ∧ h₁ = h₂ ∧ t₁ = t₂ ∧ e₁ = e₂ := by
  rw [List.append_assoc] at p₁ p₂
  obtain ⟨rfl,same⟩ := roster_unique s (p₁.symm.trans p₂)
  have hs := congrArg (List.take (80*s.signers.card)) same
  rw [← l₁,List.take_left,l₁,← l₂,List.take_left] at hs
  subst h₂
  have ts := List.append_cancel_left same
  subst t₂
  exact ⟨rfl,rfl,rfl,Option.some.inj (run₁.symm.trans run₂)⟩

namespace Honest

private theorem first_none (p : Nat → Bool) (a k : Nat) :
    first p a k = none ↔ ∀ i, a ≤ i → i < a+k → p i = false := by
  induction k generalizing a with
  | zero => exact ⟨fun _ i lo hi => by omega, fun _ => rfl⟩
  | succ k ih =>
    rw [first]
    cases h : p a with
    | true =>
      simp only [ite_true, reduceCtorEq, false_iff]
      intro all
      have := all a (by omega) (by omega)
      simp [h] at this
    | false =>
      simp only [Bool.false_eq_true, ite_false, ih]
      constructor
      · intro all i lo hi
        by_cases e : a = i
        · exact e ▸ h
        · exact all i (by omega) (by omega)
      · exact fun all i lo hi => all i (by omega) (by omega)

private theorem first_some (p : Nat → Bool) (a k n : Nat) :
    first p a k = some n → a ≤ n ∧ n < a+k ∧ p n = true ∧
      ∀ i, a ≤ i → i < n → p i = false := by
  induction k generalizing a with
  | zero => simp [first]
  | succ k ih =>
    rw [first]
    cases h : p a with
    | true =>
      simp only [ite_true, Option.some.injEq]
      rintro rfl
      exact ⟨le_rfl, by omega,h,fun i lo hi => by omega⟩
    | false =>
      simp only [Bool.false_eq_true, ite_false]
      intro result
      obtain ⟨lo,hi,hit,minimal⟩ := ih (a+1) result
      refine ⟨by omega, by omega, hit, ?_⟩
      intro i left right
      by_cases e : a = i
      · exact e ▸ h
      · exact minimal i (by omega) right

/-- Exact remaining obligation. No assumption of success is built into
    this definition or inferred from successful test cases. -/
theorem nonce_failure (s : Sponge) :
    nonce s = none ↔ ∀ n, n < 2^64 → hit s n = false := by
  simp only [nonce, first_none, Nat.zero_le, true_implies, zero_add]

theorem nonce_least {s : Sponge} {n : Nat} (h : nonce s = some n) :
    n < 2^64 ∧ hit s n = true ∧ ∀ i < n, hit s i = false := by
  have spec := first_some (hit s) 0 (2^64) n h
  simpa only [Nat.zero_le, true_and, true_implies, zero_add] using spec

end Honest

/-- The two byte cursors recover exactly one token and leave the
    unconsumed portions and transcript state intact. -/
theorem read_front_token (c : Cursor) (bs : Bytes) :
    (takeFront bs.length).run {c with front := bs ++ c.front} = some (bs,c) := by
  simp [takeFront,guard]

theorem read_back_token (c : Cursor) (bs : Bytes) :
    (takeBack bs.length).run {c with back := bs.reverse ++ c.back} = some (bs,c) := by
  simp [takeBack,guard]

theorem cached_challenge (c : Cursor) (x : Scalar) :
    challenge.run {c with ground := some x} =
      some (x,{c with ground := none, events := Event.challenge x :: c.events}) := by
  rfl

theorem nonce_read {n : Nat} (h : n < 2^64) :
    low 24 (littleEndian 24 n) = n ∧ low 8 (littleEndian 24 n) = n := by
  constructor
  · rw [low,List.take_of_length_le (by simp)]
    exact littleEndian_read (by omega)
  · change RosterSpec.le (littleEndian 8 n) = n
    exact littleEndian_read h

/-- Whenever the generator finds a nonce, the verifier reads exactly
    that nonce and caches the same next challenge. -/
theorem nonce_roundtrip (c : Cursor) {n : Nat} (hit : Honest.nonce c.sponge = some n) :
    let step := Honest.nonceStep c.sponge n
    grind.run {c with front := littleEndian 24 n ++ c.front} =
      some ((),{c with sponge := step.2.2, ground := some step.1,
                       events := Event.nonce n :: c.events}) := by
  obtain ⟨small,pass,_⟩ := Honest.nonce_least hit
  have token := read_front_token c (littleEndian 24 n)
  rw [littleEndian_length] at token
  obtain ⟨a,b⟩ := nonce_read small
  simp [Honest.hit,Honest.nonceStep] at pass
  change n < 18446744073709551616 at small
  simp [grind,token,a,b,small,guard,pass,Honest.nonceStep]


/-- Sending and replaying a root from the same initial state give the
    same updated sponge, for arbitrary surrounding messages. -/
theorem root_roundtrip (s : Sponge) (bs : Bytes) (size : bs.length = 32)
    (before after back : Bytes) (es : List Event) :
    ∃ t : Sponge,
      (Honest.sendRoot bs).run ⟨s,before,back⟩ = some ((),⟨t,before ++ bs,back⟩) ∧
      readRoot.run ⟨bs ++ after,back,s,es,none⟩ =
        some (bs,⟨after,back,t,.digest bs :: es,none⟩) := by
  have token := read_front_token ⟨after,back,s,es,none⟩ bs
  rw [size] at token
  let half := fun xs => xs ++ List.replicate 8 (0 : UInt8)
  refine ⟨absorb (absorb s (half (bs.take 16))) (half (bs.drop 16)), ?_, ?_⟩
  · simp [Honest.sendRoot,guard,size,half]
  · simp [readRoot,token,half]

theorem scalar_roundtrip (s : Sponge) (x : Scalar) (size : x < 2^192)
    (before after back : Bytes) (es : List Event) :
    let bs := littleEndian 24 x
    let t := absorb s bs
    (Honest.scalar x).run ⟨s,before,back⟩ = some ((),⟨t,before ++ bs,back⟩) ∧
    readScalar.run ⟨bs ++ after,back,s,es,none⟩ =
      some ((),⟨after,back,t,.value x :: es,none⟩) := by
  have token := read_front_token ⟨after,back,s,es,none⟩ (littleEndian 24 x)
  rw [littleEndian_length] at token
  have exactValue : low 24 (littleEndian 24 x) = x := by
    rw [low, List.take_of_length_le (by simp)]
    exact littleEndian_read size
  constructor
  · simp only [Honest.scalar,guard,ite_eq_left size]
    rfl
  · simp [readScalar,token,exactValue]

theorem challenge_roundtrip (s : Sponge) (before after back : Bytes) (es : List Event) :
    ∃ (x : Scalar) (t : Sponge),
      Honest.coin.run ⟨s,before,back⟩ = some (x,⟨t,before,back⟩) ∧
      challenge.run ⟨after,back,s,es,none⟩ =
        some (x,⟨after,back,t,.challenge x :: es,none⟩) :=
  ⟨(squeeze s).1,(squeeze s).2.2,rfl,rfl⟩

end FlatProtocol
