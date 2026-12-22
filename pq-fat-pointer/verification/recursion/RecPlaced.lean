module

public import RecPhysical
public import RecRelay

/-!
# Physical layout of the recursive authentication forest

The layout fixes row addresses, column roles, controls and which outputs
are read. The witness reads message blocks and absent sibling lanes from
the table. No layout condition asserts a digest equality for a copied
edge, a leading zero word, a leaf hash or a root comparison.
-/

@[expose] public section
namespace RecursiveV3.Physical
open FatPointer.Blake3 FatPointer.MergeAuth FatPointer.Wiring Destinations Sparse
abbrev Msg := FatPointer.MergeAuth.Message

variable {K : Type} [Field K] {n : Nat}
  {b : Circuit.Basis K} {t : Fin n → Call} {r : Fin n → Rule K n}

theorem word_at (msg : Msg) (j : Nat) (h : j < 8) :
    (Circuit.words msg)[j]'(by simp [h]) = pair msg j := by
  simp only [Circuit.words, List.getElem_ofFn, pair, word, getElem?_pos msg (2*j) (by omega),
    getElem?_pos msg (2*j+1) (by omega), Option.getD_some]

theorem zeros (ok : Valid b t r) {i : Fin n} {key : Lane → K} {leading : Fin 8}
    {first last : Bool} (loc : Located b r i (.first key leading) first last) :
    (Circuit.words (t i).input.message).take leading.val = List.replicate leading.val 0 := by
  refine List.ext_getElem (by simp) ?_
  intro j h hz
  have lo : j < leading.val := by simpa using hz
  have eq := read_message ok loc ⟨j, by omega⟩ (.fixed 0)
    (by simp [message, lo])
  rw [List.getElem_take, List.getElem_replicate, word_at _ _ (by omega)]
  exact ok.faithful _ 0 (bound ..) (by decide) (eq.trans b.zero.symm)

/-- The first input is public. Later calls point to their predecessor.
The row rule carries the control tag and includes the final block bit. -/
inductive Run (b : Circuit.Basis K) (t : Fin n → Call) (r : Fin n → Rule K n) :
    Kind K n → Bool → List Msg → Fin n → Prop where
  | last {i k start} :
      Located b r i k start true → Run b t r k start [(t i).input.message] i
  | step {i k start xs last} :
      i.val + xs.length = last.val → Located b r i k start false → Run b t r (.next i) false xs last →
        Run b t r k start ((t i).input.message :: xs) last

theorem nonempty {k start xs last} (h : Run b t r k start xs last) :
    xs.isEmpty = false := by cases h <;> rfl

theorem linked (ok : Valid b t r) {k start xs last} (h : Run b t r k start xs last)
    (d : Digest) (source : ∀ j, value (trace b t) (cv k j) = packed b d j) :
    Linked d start xs (t last).result := by
  induction h generalizing d with
  | last loc => exact ⟨_, _, compression ok loc d source, rfl⟩
  | @step i k start xs last _ loc tail ih =>
    rw [Linked, nonempty tail]
    exact ⟨_, _, compression ok loc d source, ih (t i).result (result b t i)⟩

def lead (q : Circuit.Query K) : Fin 8 := ⟨q.partial, Nat.mod_lt _ (by decide)⟩

def Leaf (b : Circuit.Basis K) (t : Fin n → Call) (r : Fin n → Rule K n)
    (q : Circuit.Query K) (row : Circuit.Row) (last : Fin n) : Prop :=
  q.skip + row.active.length = q.kind.blocks ∧
    Run b t r (.first (packed b (prefixCV leafKey true (List.replicate q.skip Circuit.zeroBlock)))
      (lead q)) (decide (q.skip = 0)) row.active last

theorem leaf (ok : Valid b t r) {q : Circuit.Query K} {row : Circuit.Row} {last : Fin n}
    (h : Leaf b t r q row last) : Circuit.WiredLeaf q row (t last).result := by
  refine ⟨⟨h.1, ?_⟩, linked ok h.2 _ (fun _ => rfl)⟩
  obtain ⟨msg, rest⟩ := row
  have steps := h.2
  unfold Circuit.Row.active at steps
  cases steps with
  | last loc => exact zeros ok loc
  | step _ loc _ => exact zeros ok loc

/-- The call indices within each leaf are consecutive. The proof uses
the successor addresses recorded by Run, not equality of any hash. -/
theorem row_at {k start xs last} (run : Run b t r k start xs last)
    (j : Nat) (hj : j < xs.length) :
    ∃ i : Fin n, i.val = last.val + 1 - xs.length + j ∧ xs[j] = (t i).input.message := by
  induction run generalizing j with
  | @last i _ _ _ =>
    have eq : j = 0 := by simp at hj; exact hj
    subst j
    exact ⟨i, by simp, rfl⟩
  | @step i k start xs last gap _ _ ih =>
    cases j with
    | zero => exact ⟨i, by rw [List.length_cons]; omega, rfl⟩
    | succ j =>
      obtain ⟨a, index, same⟩ := ih j (Nat.lt_of_succ_lt_succ hj)
      exact ⟨a, by rw [List.length_cons]; omega, same⟩

def firstRow (row : Circuit.Row) (last : Fin n) := last.val + 1 - row.active.length

/-- Exact read address of a retained message word. Even the leading
partial zeros are read from the hash table. -/
theorem read_word {q : Circuit.Query K} {row : Circuit.Row} {last : Fin n}
    (h : Leaf b t r q row last) (j : Nat) (hj : j < 8 * row.active.length) :
    ∃ i : Fin n, i.val = firstRow row last + j/8 ∧
      ((row.active.flatMap Circuit.words).map b.embed)[j]? =
        some (trace b t i ⟨4+j%8, by omega⟩) := by
  obtain ⟨i, addr, same⟩ := row_at h.2 (j/8) (by omega)
  refine ⟨i, addr, ?_⟩
  rw [List.getElem?_map, ← Addresses.column _ 0 _]
  have lookup : row.active[j/8]? = some (t i).input.message :=
    (getElem?_pos row.active (j/8) (by omega)).trans (congrArg some same)
  have lane : j % 8 < 8 := Nat.mod_lt _ (by decide)
  have ready := getElem?_pos (Circuit.words (t i).input.message) (j%8) (by simp [lane])
  rw [word_at _ _ lane] at ready
  simp [Addresses.readWord, Layout.cell, lookup, ready, trace, cell,
    show ¬ 4+j%8 < 4 by omega, show 4+j%8 < 12 by omega]

/-- An overrun would return zero. The theorem below proves that the
overrun branch is unreachable for every coefficient of a placed leaf. -/
def load (b : Circuit.Basis K) (t : Fin n → Call) (first j : Nat) : K :=
  if h : first+j/8 < n then trace b t ⟨first+j/8,h⟩ ⟨4+j%8, by omega⟩ else 0

theorem projection {q : Circuit.Query K} {row : Circuit.Row} {last : Fin n}
    (ok : Valid b t r) (shape : q.Shape) (h : Leaf b t r q row last) :
    let coeff := (Circuit.coefficients b q).drop (8*q.skip)
    let first := firstRow row last
    (∀ j < coeff.length, first+j/8 < n) ∧
    dot coeff ((List.range coeff.length).map (load b t first)) = Circuit.projection b q row := by
  have full := ((Circuit.leaf_iff ..).mp (leaf ok h)).1
  have width := Circuit.no_truncation b shape full
  rw [List.length_map, Circuit.words_length] at width
  dsimp only
  constructor
  · intro j hj
    obtain ⟨i, addr, _⟩ := read_word h j (width ▸ hj)
    exact addr ▸ i.isLt
  · unfold Circuit.projection
    congr 1
    refine List.ext_getElem (by rw [List.length_map, List.length_range, List.length_map, Circuit.words_length, width]) ?_
    intro j lhs rhs
    have hj := rhs
    rw [List.length_map, Circuit.words_length] at hj
    obtain ⟨i, addr, same⟩ := read_word h j hj
    rw [getElem?_pos _ j rhs] at same
    rw [List.getElem_map, List.getElem_range, Option.some.inj same]
    simp only [load, ← addr, dite_eq_left i.isLt]

theorem left_half (l r : Digest) (j : Nat) (h : j < 4) :
    pair (l ++ r) j = pair l j := by
  simp only [pair, word, getElem?_pos (l ++ r) (2*j) (by omega),
    getElem?_pos (l ++ r) (2*j+1) (by omega),
    getElem?_pos l (2*j) (by omega), getElem?_pos l (2*j+1) (by omega),
    Vector.getElem_append_left (by omega : 2*j < 8),
    Vector.getElem_append_left (by omega : 2*j+1 < 8)]

theorem right_half (l r : Digest) (j : Nat) (h : j < 4) :
    pair (l ++ r) (4+j) = pair r j := by
  simp only [pair, word, getElem?_pos (l ++ r) (2*(4+j)) (by omega),
    getElem?_pos (l ++ r) (2*(4+j)+1) (by omega),
    getElem?_pos r (2*j) (by omega), getElem?_pos r (2*j+1) (by omega),
    Vector.getElem_append_right _ (by omega : 8 ≤ 2*(4+j)),
    Vector.getElem_append_right _ (by omega : 8 ≤ 2*(4+j)+1),
    show 2*(4+j)-8 = 2*j by omega, show 2*(4+j)+1-8 = 2*j+1 by omega]

/-- A missing side is read from these four lanes. For a present side the
only witness datum here is the identity of the row providing the output. -/
def Reads (t : Fin n → Call) (i : Fin n) (offset : Nat) (d : Digest) :
    Option (Fin n) → Prop
  | none => ∀ j : Lane, pair (t i).input.message (offset+j.val) = pair d j.val
  | some a => d = (t a).result

theorem side (ok : Valid b t r) {i : Fin n} {kind : Kind K n}
    (loc : Located b r i kind true true) {offset : Nat} (small : offset ≤ 4)
    {d : Digest} {ref : Option (Fin n)} (seen : Reads t i offset d ref)
    (link : ∀ j : Lane, message kind ⟨offset+j.val, by omega⟩ = ref.map (fun a => .prior a j))
    (j : Lane) : pair (t i).input.message (offset+j.val) = pair d j.val := by
  cases ref with
  | none => exact seen j
  | some a =>
    apply ok.faithful _ _ (bound ..) (bound ..)
    change d = (t a).result at seen
    rw [seen]
    exact (read_message ok loc ⟨offset+j.val, by omega⟩ (.prior a j) (link j)).trans
      (result b t a j)

theorem branch (ok : Valid b t r) {i : Fin n} {l r' : Option (Fin n)}
    {x y : Digest}
    (loc : Located b r i (.node (packed b nodeKey) l r') true true)
    (left : Reads t i 0 x l) (right : Reads t i 4 y r') :
    Linked nodeKey true [x ++ y] (t i).result := by
  have a := side ok loc (by decide : 0 ≤ 4) left
    (fun j => by simpa using (Destinations.node (packed b nodeKey) l r' j).1)
  have z := side ok loc (by decide : 4 ≤ 4) right
    (fun j => (Destinations.node (packed b nodeKey) l r' j).2)
  have same : (t i).input.message = x ++ y := by
    apply pair_eq (by decide)
    intro j h
    by_cases low : j < 4
    · rw [left_half x y j low]
      simpa using a ⟨j,low⟩
    · have eq := (z ⟨j-4, by omega⟩).trans (right_half x y (j-4) (by omega)).symm
      simpa only [show 4+(j-4)=j by omega] using eq
  have result := compression ok loc nodeKey (fun _ => rfl)
  rw [same] at result
  exact ⟨_, _, result, rfl⟩

abbrev Sites (n : Nat) := Nat → Fin n

def route (qs : List Nat) (rows : Sites n) (j : Nat) :=
  if j ∈ qs then some (rows j) else none

def values (t : Fin n → Call) (rows : Sites n) : Values := fun j => (t (rows j)).result

/-- At an uncovered position the corresponding half of the physical
message is the source of the advice. A covered position has no such
assumption. Only the fixed and copy constraints tie the value down. -/
def Uncovered (t : Fin n → Call) (i : Fin n) (offset : Nat) (qs : List Nat)
    (missing : Values) (j : Nat) : Prop :=
  j ∉ qs → Reads t i offset (missing j) none

theorem routed {qs : List Nat} {missing : Values} {j offset : Nat} {i : Fin n}
    (rows : Sites n) (h : Uncovered t i offset qs missing j) :
    Reads t i offset (source qs (values t rows) missing j) (route qs rows j) := by
  by_cases mem : j ∈ qs
  · rw [source, route, ite_eq_left mem, ite_eq_left mem]
    rfl
  · rw [source, route, ite_eq_right mem, ite_eq_right mem]
    exact h mem

def Tree (b : Circuit.Basis K) (t : Fin n → Call) (r : Fin n → Rule K n)
    (missing : Advice) (expected : Digest) : Nat → List Nat → Sites n → Prop
  | 0, _, rows => (r (rows 0)).root = some (packed b expected)
  | d+1, qs, rows =>
    ∃ next : Sites n, (∀ j ∈ parents qs,
      Located b r (next j) (.node (packed b nodeKey) (route qs rows (2*j))
        (route qs rows (2*j+1))) true true ∧
      Uncovered t (next j) 0 qs (missing d) (2*j) ∧
      Uncovered t (next j) 4 qs (missing d) (2*j+1)) ∧
    Tree b t r missing expected d (parents qs) next

theorem wired (ok : Valid b t r) {missing : Advice} {expected : Digest}
    {d : Nat} {qs : List Nat} {rows : Sites n} (inside : Inside d qs)
    (placed : Tree b t r missing expected d qs rows) :
    Wired missing expected d qs (values t rows) := by
  induction d generalizing qs rows with
  | zero =>
    refine ⟨inside.1, ?_, root ok (rows 0) expected placed⟩
    intro i hi
    have h := inside.2 i hi
    omega
  | succ d ih =>
    obtain ⟨next, links, more⟩ := placed
    refine ⟨values t next, ?_, ih ((inside_step ..).mpr inside) more⟩
    intro j hj
    obtain ⟨loc, left, right⟩ := links j hj
    exact branch ok loc (routed rows left) (routed rows right)

def Placed (b : Circuit.Basis K) (t : Fin n → Call) (r : Fin n → Rule K n)
    (job : Obligation K) (w : Circuit.Witness) : Prop :=
  let q := Capacity.query job
  q.Shape ∧ Inside q.depth q.positions ∧
    ∃ rows : Sites n, (∀ i ∈ q.positions, Leaf b t r q (w.rows i) (rows i)) ∧
      Tree b t r w.missing q.root q.depth q.positions rows

theorem auth (ok : Valid b t r) {job : Obligation K} {w : Circuit.Witness}
    (placed : Placed b t r job w) : Links.Auth job w := by
  obtain ⟨shape, inside, rows, leaves, tree⟩ := placed
  exact ⟨shape, values t rows, fun i hi => leaf ok (leaves i hi), wired ok inside tree⟩

/-- No abstract binding implication remains. It suffices to establish
the concrete placement, compression gates and the base word embedding. -/
theorem represents {jobs : List (Obligation K)} {ws : List Circuit.Witness}
    (faithful : Faithful b) (gates : ∀ i, Enabled (t i))
    (placed : List.Forall₂ (Placed b t r) jobs ws) :
    Links.Represents (trace b t) (Destinations.wires r) jobs ws := by
  refine ⟨placed.length_eq, distinct r, ?_⟩
  intro h
  have ok : Valid b t r := ⟨faithful, gates, (satisfies_iff ..).mp h⟩
  exact List.Forall₂.imp (fun _ _ a => auth ok a) placed

theorem complete (m : Model K) {rate dim : Nat} {ss : List FlatSpec.Statement}
    {wire : FlatSpec.Bytes} {e : Envelope}
    {jobs : List (Obligation K)} {ws : List Circuit.Witness}
    (flat : Nat → FlatSpec.Statement → FlatSpec.Bytes → Prop)
    (profile : Schedule.plan rate ss = some dim) (read : Packed.Reads m rate ss)
    (dims : Follows m rate dim ss) (bridge : Packed.NativeBridge m rate flat ss)
    (frame : Schedule.parse rate ss wire = some e) (red : Reduce m rate ss e.parts jobs)
    (faithful : Faithful m.basis) (gates : ∀ i, Enabled (t i))
    (placed : List.Forall₂ (Placed m.basis t r) jobs ws)
    (checked : Batching.Correct (trace m.basis t) (Destinations.wires r)
      (Links.errors m.basis jobs ws).get) :
    ∃ fs, Relay.rebuild e.parts jobs ws = some fs ∧ Relay.Matched m rate flat ss wire fs :=
  Relay.from_openings m rate flat profile read dims bridge frame red
    (Links.exact_checks m.basis (represents faithful gates placed) checked)

section Interactive
variable [DecidableEq K] [Fintype K]

/-- A local count for the fixed physical table, without assuming that the
authentication equations hold. Uniform independent challenges and the
comparison with the correct terminal value are still required. -/
theorem local_bound (two : ∀ a : K, a+a = 0) (m : Model K) (rate : Nat)
    {ss : List FlatSpec.Statement} {ps : List Part}
    {jobs : List (Obligation K)} {ws : List Circuit.Witness}
    (calls : Fin (Capacity.active jobs) → Call)
    (rules : Fin (Capacity.active jobs) → Rule K (Capacity.active jobs))
    (red : Reduce m rate ss ps jobs)
    (faithful : Faithful m.basis) (gates : ∀ i, Enabled (calls i))
    (placed : List.Forall₂ (Placed m.basis calls rules) jobs ws)
    (cap : Capacity.active jobs ≤ 2^18)
    (bad : ¬ List.Forall₂ (Own m rate) ss ps)
    (s : Interactive.Family K (Packed.callLog (Capacity.active jobs))
      (Links.errors m.basis jobs ws).length K)
    (h p : Interactive.Strategy K (Packed.callLog (Capacity.active jobs))
      (Links.errors m.basis jobs ws).length) :
    Interactive.accepted (trace m.basis calls) (Destinations.wires rules)
      (Links.errors m.basis jobs ws).get s h p * 2^192 ≤
      55 * Interactive.transcripts (Fintype.card K) (Packed.callLog (Capacity.active jobs))
        (jobs.map Segments.terms).sum :=
  Interactive.forest two (card m) m rate (trace m.basis calls) (Destinations.wires rules)
    red (represents faithful gates placed) cap bad s h p

end Interactive

end RecursiveV3.Physical
