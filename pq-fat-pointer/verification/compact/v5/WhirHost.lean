module
public import WhirArithmetic
public import WhirReads
public import WhirDimensions

/-!
Interfaces between the extracted generic controller and the native host.
These are obligations for separate implementation proofs. In particular
the completed structural tape is not by itself proof of either equation
guard. The tape can contain incorrect query answers or an incorrect target.
-/
@[expose] public section
namespace Compact.Portable.WhirHost
open Aeneas Aeneas.Std Result FlatSpec FlatProtocol FlatProtocol.Algebra
open WhirDispatch RustChecked ScalarBridge WhirArithmetic WhirReads
set_option maxHeartbeats 1000000

abbrev Log := RustNonce.transcript.Read

/-- Representation choices that the host supplies. The authenticated
    rows must refer to the given old root and the sampled order. The
    representation of powers is relative to those precise occurrences. -/
structure Image (S Err P D Q W : Type) where
  read : S → Log
  progress : S → Point → List Pending → List Event → Prop
  digest : D → Bytes
  point : P → Point
  indices : Q → List Nat
  opened : FlatProtocol.Level → W → Query → Prop
  powers : P → Query → Prop
  authorized : Bytes → FlatProtocol.Level → Query → Prop
  badRows : Err
  badTerminal : Err

variable {S Err P D Q W : Type}

/-- The part of the pass already stored in the native read record. Word
    equality tracks digest halves and nonce records as well as values.
    Path equality tracks every sibling, row, and ordered occurrence. -/
structure Prefix (first now : Log) (rest : List Event) : Prop where
  values : (ReadStore.view now).scalars ++ rest.flatMap ReadStore.wordsOf =
    (ReadStore.view first).scalars
  openings : ∃ os, (ReadStore.view now).openings ++ os = (ReadStore.view first).openings ∧
    os.map (List.map MerkleFrontier.Path.leafIndex) = rest.flatMap ReadStore.metadata

theorem Prefix.complete (first now : Log) (same : Prefix first now []) : now = first := by
  have sc : (ReadStore.view now).scalars = (ReadStore.view first).scalars := by
    simpa using same.values
  obtain ⟨os,eq,order⟩ := same.openings
  have nil : os = [] := by simpa using order
  subst os
  rw [List.append_nil] at eq
  apply ReadStore.view_inj
  cases a : ReadStore.view now
  cases b : ReadStore.view first
  simp [a,b] at sc eq
  simp only [sc,eq]

structure At (m : Image S Err P D Q W) (first : Log) (s : S)
    (point : Point) (ds : List Pending) (rest : List Event) : Prop where
  ready : m.progress s point ds rest
  seen : Prefix first (m.read s) rest

/-- All the structural observations required by one WHIR suffix.
    The second-pass replay begins after the preceding constraint system.
    Root authorization and the event segmentation remain explicit. -/
inductive Tape (auth : Bytes → FlatProtocol.Level → Query → Prop) :
    List FlatProtocol.Level → Bytes → List Event → Prop where
  | advance {v : FlatProtocol.Level} {vs : List FlatProtocol.Level} {root : Bytes}
      {events post rest : List Event} {rounds : List Round} {a : Advance}
      (more : v.final = false)
      (layer_ok : (layer v.folds).run events = some (rounds,post))
      (reads : a.Reads v post rest) (bound : auth root v a.q)
      (later : Tape auth vs a.next rest) : Tape auth (v::vs) root events
  | close {v : FlatProtocol.Level} {root : Bytes} {events post : List Event}
      {rounds : List Round} {a : Close}
      (last : v.final = true)
      (layer_ok : (layer v.folds).run events = some (rounds,post))
      (reads : a.Reads v post) (bound : auth root v a.q) : Tape auth [v] root events

/-- Effects of each primitive read on a structurally completed pass.
    A body returning a wrong state, a panic, or divergence fails these
    obligations. None of the controller functions are assumed correct. -/
structure Reads (r : Driver S Err E P D Q W) (m : Image S Err P D Q W)
    (g : Shape) (first : Log) : Prop where
  sumcheck : ∀ s point ds es n (rounds : List Round) rest claim,
    At m first s point ds es → point.length + n.val ≤ g.mu →
    (layer n.val).run es = some (rounds,rest) →
    ∃ xs f t, r.sumcheck s claim 3#usize n = ok (.Ok (xs,f),t) ∧
      m.point xs = rounds.map Round.t ∧ (m.point xs).length = n.val ∧
      scalar f = fold rounds (scalar claim) ∧ At m first t point ds rest
  extend : ∀ s point ds es xs, At m first s point ds es →
    point.length + (m.point xs).length ≤ g.mu →
    ∃ start t, r.extend s xs = ok (start,t) ∧ start.val = (point ++ m.point xs).length ∧
      At m first t (point ++ m.point xs) ds es
  digest : ∀ s point ds d rest, At m first s point ds (.digest d :: rest) →
    ∃ root t, r.next_digest s = ok (.Ok root,t) ∧ m.digest root = d ∧ At m first t point ds rest
  draws : ∀ s point ds es (n : Usize) z rest, At m first s point ds es →
    point.length + n.val = g.mu → (many n.val Algebra.sample).run es = some (z,rest) →
    ∃ zs t, r.samples s n = ok (zs,t) ∧ m.point zs = z ∧
      (m.point zs).length = n.val ∧ At m first t point ds rest
  value : ∀ s point ds x rest, At m first s point ds (.value x :: rest) →
    ∃ y t, r.next_scalar s = ok (.Ok y,t) ∧ scalar y = x ∧ At m first t point ds rest
  residual : ∀ s point ds es (n : Usize) xs rest, At m first s point ds es →
    n.val ≤ 32 → (many n.val Algebra.value).run es = some (xs,rest) →
    ∃ ys t, r.next_scalars s n = ok (.Ok ys,t) ∧ m.point ys = xs ∧
      (m.point ys).length = n.val ∧ At m first t point ds rest
  grind : ∀ s point ds nonce rest, At m first s point ds (.nonce nonce :: rest) →
    ∃ t, r.grind_check s 17#u32 = ok (.Ok (),t) ∧ At m first t point ds rest
  indices : ∀ s point ds es (depth count : Usize) (v : FlatProtocol.Level) (q : Query) rest,
    At m first s point ds es → v ∈ levels g → (∃ root, m.authorized root v q) → q.Reads v es rest →
    depth.val = v.depth → count.val = v.count →
    ∃ qs t, r.sample_queries s depth count = ok (qs,t) ∧ m.indices qs = q.indices ∧
      At m first t point ds (q.suffix v rest)
  sample : ∀ s point ds x rest, At m first s point ds (.challenge x :: rest) →
    ∃ y t, r.sample s = ok (y,t) ∧ scalar y = x ∧ At m first t point ds rest
  merkle : ∀ s point ds (v : FlatProtocol.Level) (q : Query) rest root
      (depth words leaf : Usize) qs,
    At m first s point ds (.opening v q.indices q.rows :: rest) →
    v ∈ levels g → m.authorized (m.digest root) v q → depth.val = v.depth →
    words.val = v.words → leaf.val = ReadStore.width v → m.indices qs = q.indices →
    ∃ rows t, r.merkle s root depth qs words leaf = ok (.Ok rows,t) ∧ m.opened v rows q ∧
      At m first t point ds rest

/-- These two obligations are discharged by WhirBatch.from_rows
    when the reader uses the extracted loops and each row is folded
    correctly. -/
structure Batching (r : Driver S Err E P D Q W) (m : Image S Err P D Q W)
    (g : Shape) : Prop where
  powers : ∀ t qs (q : Query) (v : FlatProtocol.Level), v ∈ levels g → q.indices.length = v.count →
    scalar t = q.mix → m.indices qs = q.indices →
    ∃ ws, r.powers t qs = ok ws ∧ m.powers ws q
  batch : ∀ ys xs ws (q : Query) (v : FlatProtocol.Level),
    v ∈ levels g → m.opened v ys q → (m.point xs).length = v.folds → m.powers ws q →
    ∃ b, r.batch (v.folds == 6) ys xs ws = ok b ∧
      scalar b = poly (answers q v (m.point xs)) q.mix

/-- The host's delayed closures and the final basis lookup.
    No completed field or row operation appears in this premise. -/
structure Glue (r : Driver S Err E P D Q W) (m : Image S Err P D Q W)
    (g : Shape) (first : Log) (basis : Weight) : Prop where
  pushOOD : ∀ s point ds es t (start : Usize) z, At m first s point ds es →
    ds.length < 12 → start.val = point.length → point.length + (m.point z).length = g.mu →
    ∃ u t', r.glue_ood s t start z = ok t' ∧
      (∀ p, ValidPoint g.mu p → scalar (u p) = Algebra.eq (m.point z) (p.drop start.val)) ∧
      At m first t' point (ds ++ [(t,u)]) es
  pushQueries : ∀ s point ds es t (start n : Usize) qs ws (q : Query) (v : FlatProtocol.Level),
    At m first s point ds es → ds.length < 12 → start.val = point.length →
    point.length + n.val = g.mu → v ∈ levels g → n.val = v.remaining →
    m.indices qs = q.indices → m.powers ws q →
    ∃ u t', r.glue_queries s t start n qs ws = ok t' ∧
      (∀ p, ValidPoint g.mu p → scalar (u p) =
        poly (q.indices.map (column (normalizers v.remaining) · (p.drop start.val))) q.mix) ∧
      At m first t' point (ds ++ [(t,u)]) es
  full : ∀ s point ds tail, At m first s point ds [] →
    point.length + (m.point tail).length = g.mu →
    ∃ p, r.full_point s tail = ok p ∧ m.point p = point ++ m.point tail ∧
      ValidPoint g.mu (m.point p)
  lookup : ∀ s point ds p, At m first s point ds [] → ValidPoint g.mu (m.point p) →
    Lookup r s p ds (m.point p)
  initial : ∀ s point ds p, At m first s point ds [] → ValidPoint g.mu (m.point p) →
    ∃ b, r.basis s p 6#usize = ok b ∧ scalar b = basis ((m.point p).drop 6 ++ (m.point p).take 6)

/-- Generic arithmetic contracts. WhirFold.equations proves the new
    concrete driver satisfies these from just the delayed-closure inputs. -/
structure Equations (r : Driver S Err E P D Q W) (m : Image S Err P D Q W)
    (g : Shape) (first : Log) (basis : Weight) : Prop extends Batching r m g, Glue r m g first basis where
  field : WhirArithmetic.Field r
  checkRows : ∀ (n : Usize) residual xs qs ys (a : Close) (v : FlatProtocol.Level),
    v ∈ levels g → v.final = true → n.val = v.remaining → m.point residual = a.residual →
    (m.point residual).length = 2^v.remaining → (m.point xs).length = v.folds →
    m.indices qs = a.q.indices → m.opened v ys a.q →
    r.check_rows (v.folds == 6) n residual xs qs ys =
      ok (if matchesRows a v (m.point xs) then .Ok () else .Err m.badRows)
  eval : ∀ residual tail, (m.point residual).length = 2^(m.point tail).length →
    (m.point tail).length ≤ 5 →
    ∃ b, r.eval residual tail = ok (.Ok b) ∧ scalar b = mle (m.point residual) (m.point tail)
  terminal : ∀ x y, r.terminal x y =
    ok (if scalar y == scalar x then .Ok () else .Err m.badTerminal)

end Compact.Portable.WhirHost
