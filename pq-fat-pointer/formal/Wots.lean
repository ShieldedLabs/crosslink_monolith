module

public import FatPointer

@[expose] public section

open Clean
namespace FatPointer.Wots

/-- The per-layer BLINCS-128 WOTS digit multiset. A digest fixes the order. -/
def buckets : List ℕ :=
  List.replicate 23 0 ++ List.replicate 14 1 ++ List.replicate 12 2 ++
  List.replicate 9 3 ++ List.replicate 6 4

/-- Epoch's thermometer bit for step s, numbered from zero. -/
def active (d s : ℕ) : Bool := decide (4 - s ≤ d)

/-- The Rust loop visits just the final d positions and preserves each position's
original step number in the tweak. -/
def steps (d : ℕ) : List ℕ := List.range' (4 - d) d

def cost (ds : List ℕ) : ℕ := (ds.map fun d => (steps d).length).sum

theorem layer_cost {ds : List ℕ} (h : ds.Perm buckets) :
    ds.length = 64 ∧ cost ds = 89 := by
  refine ⟨h.length_eq.trans (by decide), ?_⟩
  unfold cost
  rw [(h.map fun d => (steps d).length).sum_eq]
  decide

theorem signature_cost {a b c : List ℕ}
    (ha : a.Perm buckets) (hb : b.Perm buckets) (hc : c.Perm buckets) :
    cost a + cost b + cost c = 267 ∧
    4 * (a.length + b.length + c.length) - (cost a + cost b + cost c) = 501 := by
  obtain ⟨la, ca⟩ := layer_cost ha
  obtain ⟨lb, cb⟩ := layer_cost hb
  obtain ⟨lc, cc⟩ := layer_cost hc
  omega

variable {α : Type}

/-- H takes the original step number and current node. The public seed, tree,
layer, leaf and chain can all be fixed arbitrarily in the closure H. -/
def gated (H : ℕ → α → α) (x : α) (d : ℕ) : α :=
  [0, 1, 2, 3].foldl (fun v s => if active d s then H s v else v) x

def skipped (H : ℕ → α → α) (x : α) (d : ℕ) : α :=
  (steps d).foldl (fun v s => H s v) x

theorem same_endpoint (H : ℕ → α → α) (x : α) {d : ℕ} (hd : d ≤ 4) :
    skipped H x d = gated H x d := by
  have cases : d = 0 ∨ d = 1 ∨ d = 2 ∨ d = 3 ∨ d = 4 := by omega
  rcases cases with rfl | rfl | rfl | rfl | rfl <;> rfl

/-- Every verified WOTS public-key node is unchanged, independently of the
digest's ordering of digits and of the compression function. -/
theorem all_endpoints {ds : List ℕ} (h : ds.Perm buckets) (H : ℕ → ℕ → α → α) (x : ℕ → α) :
    (ds.zipIdx.map fun (d, i) => skipped (H i) (x i) d) =
    (ds.zipIdx.map fun (d, i) => gated (H i) (x i) d) := by
  apply List.map_congr_left
  rintro ⟨d, i⟩ hi
  apply same_endpoint
  have hd : d ∈ ds := by
    simpa using List.mem_map_of_mem (f := Prod.fst) hi
  have hb := h.mem_iff.mp hd
  simp [buckets] at hb
  omega

variable {p : ℕ} [Fact p.Prime]

structure Gate (F : Type) where
  enabled : F
  current : F
  candidate : F
  result : F
deriving ProvableStruct

/-- A single field element of a gated chain step. The candidate is supplied
by the address-specific hash computation. The same bit selects every limb. -/
def gate : FormalAssertion (F p) Gate where
  main g := do
    assertBool g.enabled
    g.result === g.current + g.enabled * (g.candidate - g.current)
  Spec g := IsBool g.enabled ∧
    g.result = if g.enabled = 1 then g.candidate else g.current
  soundness := by
    circuit_proof_start
    obtain ⟨bit, output⟩ := h_holds
    refine ⟨bit, ?_⟩
    rcases bit with h | h <;> simp [h, output]
  completeness := by
    circuit_proof_start
    obtain ⟨bit, output⟩ := h_spec
    refine ⟨bit, ?_⟩
    rcases bit with h | h <;> simp [h, output]

theorem gate_iff (d s : ℕ) (current candidate result : F p) :
    (gate (p := p)).Spec ⟨if active d s then 1 else 0, current, candidate, result⟩ ↔
    result = if active d s then candidate else current := by
  cases active d s <;> simp [gate, IsBool]

end FatPointer.Wots
