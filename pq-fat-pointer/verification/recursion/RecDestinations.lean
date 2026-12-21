module

public import RecSoundness

/-!
# The 18 base-field columns of one BLAKE3 call

Enumerating destination cells produces the fixed and copy instructions.
Each column has just one role in an authentication call. The additional
WHIR equations use a separate coefficient for each check and may read
the same cell repeatedly. A rule describes one physical row, so all
references are in the single table indexed by Fin n.
-/

@[expose] public section
namespace RecursiveV3.Destinations
open FatPointer.Wiring

inductive Source (K : Type) (n : Nat)
  | fixed (x : K)
  | prior (row : Fin n) (lane : Lane)

inductive Kind (K : Type) (n : Nat)
  /-- A new leaf starts at its public chaining value. Each other block
  reads the previous output. Leading zeros live in its first block only. -/
  | first (key : Lane → K) (leading : Fin 8)
  | next (prev : Fin n)
  /-- None denotes an absent sibling, whose digest is supplied as advice. -/
  | node (key : Lane → K) (left right : Option (Fin n))

structure Rule (K : Type) (n : Nat) where
  kind : Kind K n
  /-- Packed byte length in the low 32 bits, flags in the high 32 bits. -/
  control : K
  root : Option (Lane → K)

variable {K : Type} {n : Nat}

def cv (k : Kind K n) (lane : Lane) : Source K n :=
  match k with
  | .first key _ | .node key .. => .fixed (key lane)
  | .next i => .prior i lane

def message [Zero K] (k : Kind K n) (j : Fin 8) : Option (Source K n) :=
  match k with
  | .first _ p => if j.val < p.val then some (.fixed 0) else none
  | .next _ => none
  | .node _ l r =>
    let half := if j.val < 4 then l else r
    half.map fun i => .prior i ⟨j.val % 4, by omega⟩

def atColumn [Zero K] (a : Rule K n) (c : Col) : Option (Source K n) :=
  if h : c.val < 4 then some (cv a.kind ⟨c.val,h⟩)
  else if h : c.val < 12 then message a.kind ⟨c.val-4, by omega⟩
  else if c.val = 12 then some (.fixed 0)
  else if c.val = 13 then some (.fixed a.control)
  else a.root.map fun root => .fixed (root ⟨c.val-14, by omega⟩)

def value (t : Fin n → Col → K) : Source K n → K
  | .fixed x => x
  | .prior i j => t i (output j)

def instruction (i : Fin n) (j : Col) : Source K n → Wire K n
  | .fixed x => .fix i j x
  | .prior a b => .copy i j a b

def emit [Zero K] (rules : Fin n → Rule K n) (x : Fin n × Col) :=
  (atColumn (rules x.1) x.2).map (instruction x.1 x.2)

noncomputable def wires [Zero K] (rules : Fin n → Rule K n) :=
  (Finset.univ : Finset (Fin n × Col)).toList.filterMap (emit rules)

theorem destination [Zero K] (rules : Fin n → Rule K n) (x : Fin n × Col) (w : Wire K n)
    (h : emit rules x = some w) : (w.row, w.col) = x := by
  obtain ⟨src, _, rfl⟩ := Option.map_eq_some_iff.mp h
  cases src <;> rfl

theorem distinct [Zero K] (rules : Fin n → Rule K n) : Distinct (wires rules) := by
  apply List.pairwise_filterMap.mpr
  apply (List.nodup_iff_pairwise_ne.mp (Finset.nodup_toList _)).imp
  intro x y ne a ha b hb
  by_contra! same
  exact ne ((destination rules x a ha).symm.trans
    ((Prod.ext same.1 same.2).trans (destination rules y b hb)))

def Holds [Zero K] (rules : Fin n → Rule K n) (t : Fin n → Col → K) : Prop :=
  ∀ i c src, atColumn (rules i) c = some src → t i c = value t src

theorem satisfies_iff [Zero K] (rules : Fin n → Rule K n) (t : Fin n → Col → K) :
    Satisfies (wires rules) t ↔ Holds rules t := by
  constructor
  · intro ok i c src h
    have mem : instruction i c src ∈ wires rules :=
      List.mem_filterMap.mpr ⟨(i,c), by simp, by simp [emit, h]⟩
    have eq := ok _ mem
    cases src <;> exact eq
  · intro ok w hw
    obtain ⟨⟨i,c⟩, _, h⟩ := List.mem_filterMap.mp hw
    obtain ⟨src, obs, rfl⟩ := Option.map_eq_some_iff.mp h
    have eq := ok i c src obs
    cases src <;> exact eq

theorem start [Zero K] (r : Rule K n) (j : Lane) :
    atColumn r ⟨j.val, by omega⟩ = some (cv r.kind j) := by
  simp [atColumn, j.isLt]

theorem data [Zero K] (r : Rule K n) (j : Fin 8) :
    atColumn r ⟨4+j.val, by omega⟩ = message r.kind j := by
  have lo : ¬ 4+j.val < 4 := by omega
  have hi : 4+j.val < 12 := by omega
  simp [atColumn, lo, hi]

theorem constants [Zero K] (r : Rule K n) :
    atColumn r 12 = some (.fixed 0) ∧ atColumn r 13 = some (.fixed r.control) := by
  constructor <;> rfl

theorem finish [Zero K] (r : Rule K n) (j : Lane) :
    atColumn r (output j) = r.root.map (fun root => .fixed (root j)) := by
  simp [output, atColumn, show ¬ 14+j.val < 12 by omega, show ¬ 14+j.val < 4 by omega,
    show 14+j.val ≠ 12 by omega, show 14+j.val ≠ 13 by omega]

theorem node [Zero K] (key : Lane → K) (l r : Option (Fin n)) (j : Lane) :
    message (.node key l r) ⟨j.val, by omega⟩ = l.map (fun i => .prior i j) ∧
    message (.node key l r) ⟨4+j.val, by omega⟩ = r.map (fun i => .prior i j) := by
  have bound := j.isLt
  simp [message, bound, Nat.mod_eq_of_lt bound, show (4+j.val)%4 = j.val by omega]

section Interactive
variable [Field K] [DecidableEq K] [Fintype K]

omit [DecidableEq K] in
/-- A modeled scalar really has 192 bits of representation. This requires
the stipulated bijection, including all 24-byte strings. -/
theorem card (m : Model K) : Fintype.card K = 2^192 := by
  rw [Fintype.card_congr (m.scalar.trans (FlatSpec.unsigned 24).symm), Fintype.card_fin]
  rfl

/-- The fixed/copy schedule is generated by column, so distinctness and
the field size follow internally. Matching the successful physical hash
calls and position map to the logical witnesses is the remaining premise. -/
theorem local_bound (two : ∀ a : K, a+a = 0) (m : Model K) (rate : Nat)
    {ss : List FlatSpec.Statement} {ps : List Part}
    {jobs : List (Obligation K)} {ws : List Circuit.Witness}
    (trace : Fin (Capacity.active jobs) → Col → K)
    (rules : Fin (Capacity.active jobs) → Rule K (Capacity.active jobs))
    (red : Reduce m rate ss ps jobs)
    (aligned : jobs.length = ws.length)
    (binding : Holds rules trace → List.Forall₂ Links.Auth jobs ws)
    (cap : Capacity.active jobs ≤ 2^18)
    (bad : ¬ List.Forall₂ (Own m rate) ss ps)
    (s : Interactive.Family K (Packed.callLog (Capacity.active jobs))
      (Links.errors m.basis jobs ws).length K)
    (h p : Interactive.Strategy K (Packed.callLog (Capacity.active jobs))
      (Links.errors m.basis jobs ws).length) :
    Interactive.accepted trace (wires rules) (Links.errors m.basis jobs ws).get s h p * 2^192 ≤
      55 * Interactive.transcripts (Fintype.card K) (Packed.callLog (Capacity.active jobs))
        (jobs.map Segments.terms).sum :=
  Interactive.forest two (card m) m rate trace (wires rules) red
    ⟨aligned, distinct rules, fun valid => binding ((satisfies_iff ..).mp valid)⟩ cap bad s h p

end Interactive

end RecursiveV3.Destinations
