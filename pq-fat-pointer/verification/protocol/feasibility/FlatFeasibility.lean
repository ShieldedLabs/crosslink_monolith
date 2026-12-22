module

public import FlatProtocol
public import FlatCopies

/-!
M3 feasibility checks for flat proofs. The cost study is separate from
the accepted wire language. It defines neither a prover nor a verifier.
The conditional conclusions about extraction use the existing M2 games.
-/

@[expose] public section
namespace FlatFeasibility
open FlatProtocol FlatSpec FlatContract
open scoped ENNReal

private def unpack (d x : Nat) : List Nat :=
  ((List.range' 0 (192 / d)).map fun y => x >>> (y * d) % 2^d).reverse

private def scan (d : Nat) (acc : List Nat) (indices : List Nat) : Walk (List Nat) :=
  indices.foldlM (fun b _ => (fun x => unpack d x ++ b) <$> challenge) acc

private theorem scan_ok (d : Nat) (acc : List Nat) (indices : List Nat) (c : Cursor)
    (bounded : ∀ q ∈ acc, q < 2^d) :
    ∃ qs t, (scan d acc indices).run c = some (qs,t) ∧
      (indices ≠ [] → t.ground = none) ∧
      qs.length = acc.length + indices.length * (192/d) ∧
      ∀ q ∈ qs, q < 2^d := by
  induction indices generalizing acc c with
  | nil => exact ⟨acc,c,rfl,by simp,by simp,bounded⟩
  | cons i is ih =>
    obtain ⟨x,b,sample,reset⟩ :
        ∃ x b, challenge.run c = some (x,b) ∧ b.ground = none := by
      cases h : c.ground <;> simp [challenge,h]
    have next : ∀ q ∈ unpack d x ++ acc, q < 2^d := by
      intro q mem
      rcases List.mem_append.mp mem with left | right
      · obtain ⟨j,_,rfl⟩ := List.mem_map.mp (List.mem_reverse.mp left)
        exact Nat.mod_lt _ (by positivity)
      · exact bounded q right
    obtain ⟨qs,t,eq,cleared,len,small⟩ := ih _ b next
    have ground : t.ground = none := by
      by_cases h : is = []
      · subst is
        change some (_,b) = _ at eq
        cases eq
        exact reset
      · exact cleared h
    refine ⟨qs,t,?_,fun _ => ground,?_,small⟩
    · simp only [scan, List.foldlM_cons, StateT.run_bind, StateT.run_map, sample]
      exact eq
    · simp [len, unpack, Nat.add_mul, Nat.add_assoc, Nat.add_comm]

/-- The existing reader obtains the exact number of in-range indices,
    for every initial state with or without a cached challenge. -/
theorem draws (v : Level) (c : Cursor) (lo : 0 < v.depth) (hi : v.depth ≤ 64)
    (positive : v.count > 0) :
    ∃ qs t, (positions v).run c = some (qs,t) ∧ t.ground = none ∧
      qs.length = v.count ∧ ∀ q ∈ qs, q < 2^v.depth := by
  let n := 192 / v.depth
  let rounds := (v.count + n - 1) / n
  have hn : 0 < n := Nat.div_pos (by omega) lo
  have hr : 0 < rounds := Nat.div_pos (by omega) hn
  have enough : v.count ≤ rounds * n := by
    have := Nat.lt_div_mul_add (a := v.count+n-1) hn
    unfold rounds
    omega
  have ne : List.range' 0 rounds ≠ [] := by
    intro empty
    have := congrArg List.length empty
    simp at this
    omega
  obtain ⟨qs,t,eq,cleared,len,small⟩ := scan_ok v.depth [] (List.range' 0 rounds) c (by simp)
  refine ⟨qs.reverse.take v.count,t,?_,cleared ne,?_,?_⟩
  · simp [positions, lo, hi, guard]
    unfold scan unpack at eq
    exact ⟨qs,eq,rfl⟩
  · rw [List.length_take, List.length_reverse, len, List.length_range']
    exact min_eq_left (by simpa [n] using enough)
  · exact fun q mem => small q (List.mem_reverse.mp (List.mem_of_mem_take mem))

/-- The failure case of this individual step is exactly the absence of
    any passing nonce. Other generator steps have their own obligations. -/
theorem sampler_iff (v : Level) (w : Honest.Writer)
    (lo : 0 < v.depth) (hi : v.depth ≤ 64) (positive : v.count > 0) :
    ((Honest.sampleRows v).run w = none) ↔
      ∀ n, n < 2^64 → Honest.hit w.sponge n = false := by
  rw [← Honest.nonce_failure]
  cases h : Honest.nonce w.sponge with
  | none => simp [Honest.sampleRows,h]
  | some n =>
    let next := Honest.nonceStep w.sponge n
    let c : Cursor := {front := [], back := [], sponge := next.2.2, ground := some next.1}
    obtain ⟨qs,t,run,cleared,_,_⟩ := draws v c lo hi positive
    dsimp [c,next] at run
    simp [Honest.sampleRows,h,run,cleared,guard]

/-- Cost study only. These counts have no effect on the enabled profile. -/
def directCounts : Nat → List Nat
  | 18 => [257,64,37]
  | 19 => [257,65,37]
  | 20 => [257,65,37,25]
  | 21 | 22 | 23 => [258,65,37,26]
  | 24 | 25 => [258,65,37,26,20]
  | 26 | 27 => [259,65,37,26,20]
  | 28 => [259,65,37,26,20,16]
  | 29 => [260,65,37,26,20,16]
  | 30 => [260,65,37,26,20,17]
  | _ => []

def directLevels (g : Shape) : List Level :=
  (levels g).zipWith (fun v n => {v with count := n}) (directCounts g.mu)

/-- Same shape and token widths with one 24-byte nonce removed per level.
    Charge a full path for each index, including repeated indices. -/
def directEstimate (n k : Nat) : Nat :=
  let g := shape k
  let path := ((directLevels g).map fun v => v.count * (8*v.words + 32*v.depth)).sum
  12 + 52*n + 80*k + (frontBytes g - 24*(levels g).length) + path

def usable (v : Level) : Bool := 0 < v.depth && v.depth ≤ 64 && 0 < v.count

def fits (k : Nat) : Bool :=
  let g := shape k
  18 ≤ g.mu && g.mu ≤ 27 && !(levels g).isEmpty &&
  (levels g).length == (directCounts g.mu).length &&
  (levels g).all usable && (directLevels g).all usable &&
  24*(levels g).length ≤ frontBytes g &&
  estimate 1024 k ≤ 533116 && directEstimate 1024 k ≤ 591140

set_option maxHeartbeats 1200000 in
set_option maxRecDepth 8192 in
private theorem all_fit : (List.range' 1 1024).all fits = true := by
  decide +kernel

theorem full :
    estimate 1024 1024 = 533116 ∧ directEstimate 1024 1024 = 591140 ∧
    ((levels (shape 1024)).map Level.count).sum = 354 ∧
    ((directLevels (shape 1024)).map Level.count).sum = 407 := by
  decide +kernel

private theorem checked {k : Nat} (lo : 1 ≤ k) (hi : k ≤ 1024) :
    fits k = true := by
  apply (List.all_eq_true.mp all_fit) k
  exact List.mem_range'.mpr ⟨k-1,by omega,by omega⟩

theorem level_checks {k : Nat} (lo : 1 ≤ k) (hi : k ≤ 1024) :
    18 ≤ (shape k).mu ∧ (shape k).mu ≤ 27 ∧ levels (shape k) ≠ [] ∧
    (levels (shape k)).length = (directCounts (shape k).mu).length ∧
    (∀ v ∈ levels (shape k), usable v = true) ∧
    (∀ v ∈ directLevels (shape k), usable v = true) ∧
    24*(levels (shape k)).length ≤ frontBytes (shape k) := by
  have h := checked lo hi
  simp [fits, and_assoc] at h
  obtain ⟨a,b,c,d,e,f,g,_⟩ := h
  exact ⟨a,b,c,d,e,f,g⟩

/-- These maxima concern the two size formulae. They do not by
    themselves bound output from any implementation. -/
theorem estimated_sizes {k n : Nat} (lo : 1 ≤ k) (members : k ≤ n) (hi : n ≤ 1024) :
    estimate n k ≤ 533116 ∧ directEstimate n k ≤ 591140 ∧ 591140 < cap := by
  have h := checked lo (members.trans hi)
  simp only [fits, Bool.and_eq_true, decide_eq_true_eq] at h
  have a := h.1.2
  have b := h.2
  unfold estimate at a ⊢
  dsimp only [directEstimate] at b ⊢
  unfold cap
  omega


/-- Specialise the exact failure criterion to every supported size. -/
theorem current_sampling {k : Nat} (lo : 1 ≤ k) (hi : k ≤ 1024)
    (v : Level) (member : v ∈ levels (shape k)) (w : Honest.Writer) :
    ((Honest.sampleRows v).run w = none) ↔
      ∀ n, n < 2^64 → Honest.hit w.sponge n = false := by
  have good := (level_checks lo hi).2.2.2.2.1 v member
  simp [usable] at good
  exact sampler_iff v w good.1.1 good.1.2 good.2

/-- With no nonce to cache, the existing index reader always succeeds
    for the proposed counts. This theorem concerns only index generation. -/
theorem direct_draws {k : Nat} (lo : 1 ≤ k) (hi : k ≤ 1024)
    (v : Level) (member : v ∈ directLevels (shape k)) (s : Sponge) :
    ∃ qs t, (positions v).run {front := [], back := [], sponge := s} = some (qs,t) ∧
      t.ground = none ∧ qs.length = v.count ∧ ∀ q ∈ qs, q < 2^v.depth := by
  have good := (level_checks lo hi).2.2.2.2.2.1 v member
  simp [usable] at good
  exact draws _ _ good.1.1 good.1.2 good.2

section Relay
variable {m : Model} {S : System} {c : Config} {E : Experiment m S c}
  {B : Budget m} {error loss : ℝ≥0∞}

/-- A fixed public forwarding program can receive many different
    accepted requests. Even when the request is outside the issuance
    log, the same extractor must cover every in-scope input. -/
theorem forwarded (h : KnowledgeSoundness E B .strict error loss)
    (a : E.Program) (active : ∃ z, InScope E B a z) :
    ∃ e, ∀ z, InScope E B a z →
      (E.jointCost a e z).fits B.extractor ∧
      ∀ r, Accepts S c r → (∀ x ∈ (E.run a z).support, x.request = r) →
        1 ≤ (E.joint a e z).toOuterMeasure
              {x | x.publicOutput.request = r ∧ Opens r.statement x.opening} + error + loss := by
  obtain ⟨e, works⟩ := h.events a active
  refine ⟨e, ?_⟩
  intro z scope
  obtain ⟨cost,_,bound⟩ := works z scope
  refine ⟨cost, ?_⟩
  intro r ok copies
  have mass : (E.run a z).toOuterMeasure {x | x.request = r} = 1 :=
    (PMF.toOuterMeasure_apply_eq_one_iff ..).mpr copies
  rw [← mass]
  apply le_trans (bound _ (fun x (hit : x.request = r) => hit.symm ▸ ok))
  apply add_le_add_left
  apply add_le_add_left
  apply (E.joint a e z).toOuterMeasure.mono
  rintro x ⟨hit,opened⟩
  change x.publicOutput.request = r at hit
  exact ⟨hit,hit ▸ opened⟩

/-- To retain strict extraction when reasoning separately about new and
    issued requests, both estimates must apply to the very same joint run.
    A history of public certificates alone supplies no such estimate. -/
theorem combine {fresh copies : ℝ≥0∞} (live : Live E B)
    (limits : fresh + copies + loss < 1)
    (split : ∀ a, (∃ z, InScope E B a z) → ∃ e, ∀ z, InScope E B a z →
      (E.jointCost a e z).fits B.extractor ∧
      Close (E.run a z) ((E.joint a e z).map Joint.publicOutput) loss ∧
      (E.joint a e z).toOuterMeasure {x | ExtractionFailure E .issuedOnly z x} ≤ fresh ∧
      (E.joint a e z).toOuterMeasure {x | x.publicOutput.request ∈ E.history z ∧
        ¬ Opens x.publicOutput.request.statement x.opening} ≤ copies) :
    KnowledgeSoundness E B .strict (fresh + copies) loss := by
  refine ⟨live,limits,?_⟩
  intro a possible
  obtain ⟨e,works⟩ := split a possible
  refine ⟨e,?_⟩
  intro z hz
  obtain ⟨cost,close,bound,history⟩ := works z hz
  refine ⟨cost,close,?_⟩
  let new := {x : Joint | ExtractionFailure E .issuedOnly z x}
  let old := {x : Joint | x.publicOutput.request ∈ E.history z ∧
    ¬ Opens x.publicOutput.request.statement x.opening}
  let μ := (E.joint a e z).toOuterMeasure
  apply le_trans (μ.mono (s₂ := new ∪ old) ?_)
  · exact (MeasureTheory.measure_union_le (μ := μ) new old).trans
      (add_le_add bound history)
  · rintro x ⟨ok,_,missing⟩
    by_cases issued : x.publicOutput.request ∈ E.history z
    · exact Or.inr ⟨issued,missing⟩
    · exact Or.inl ⟨ok,issued,missing⟩

end Relay
end FlatFeasibility
