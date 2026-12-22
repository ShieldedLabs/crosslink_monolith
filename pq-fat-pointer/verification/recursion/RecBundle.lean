module

public import RecCapacity
public import RecContract

/-!
# What acceptance of a v3 parent would imply

The opening split is proved for arbitrary walks. The relation to the live
native transcript and the compressed argument are separate obligations.
No premise requires the submitter to possess signatures. In particular,
existence of a witness is not an efficient or distributional extractor.
-/

@[expose] public section
namespace RecursiveV3
open FlatSpec Schedule Capacity

variable {K : Type} [Field K]
variable (m : Model K) (rate : Nat)

/-- Every successful native replay has to use the public ladder. -/
def Follows (mu : Nat) (ss : List Statement) : Prop :=
  ∀ s ∈ ss, ∀ pre vs jobs, defer (m.replay rate s pre) vs = some jobs →
    Scheduled rate mu jobs

theorem segments {mu : Nat} {ss : List Statement} {ps : List Part}
    {jobs : List (Obligation K)} (h : Reduce m rate ss ps jobs) (ok : Follows m rate mu ss) :
    ∃ cs : List (List (Obligation K)), cs.length = ss.length ∧ cs.flatten = jobs ∧
      ∀ child ∈ cs, Scheduled rate mu child := by
  induction h with
  | nil => exact ⟨[], rfl, rfl, by simp⟩
  | @cons s ss p ps vs jobs rest e d _ ih =>
    obtain ⟨cs, count, concat, all⟩ := ih fun t ht => ok t (by simp [ht])
    exact ⟨jobs :: cs, by simp [count], by simp [concat],
      List.forall_mem_cons.mpr ⟨ok s (by simp) _ _ _ d, all⟩⟩

theorem fits {mu : Nat} {ss : List Statement} {ps : List Part}
    {jobs : List (Obligation K)} (h : Reduce m rate ss ps jobs)
    (hp : plan rate ss = some mu) (ok : Follows m rate mu ss) :
    1 ≤ active jobs ∧ active jobs ≤ 2^18 := by
  obtain ⟨cs, count, rfl, all⟩ := segments m rate h ok
  obtain ⟨⟨_, _, lo, hi⟩, allowed, _⟩ := (plan_iff ..).mp hp
  obtain ⟨positive, _, bound⟩ := forest_bound allowed cs (by omega) (by omega) all
  exact ⟨positive, bound⟩

/-- The model fixes the rate and actual statements externally. The
preimage is obtained by slicing the submitted certificate as in Rust. -/
def input (ss : List Statement) (wire : Bytes) (e : Envelope)
    (jobs : List (Obligation K)) : Input K :=
  ⟨rate, seedBytes rate ss (wire.take (wire.length - e.body.length)), jobs⟩

def Accepted (ss : List Statement) (wire : Bytes) : Prop :=
  ∃ e jobs, parse rate ss wire = some e ∧ Reduce m rate ss e.parts jobs ∧
    (1 ≤ active jobs ∧ active jobs ≤ 2^18) ∧
    m.verifyBody (input rate ss wire e jobs) e.body

/-- Determinacy of the entire pre-hash instance at the native boundary.
The proof body is left to the packed verifier. -/
theorem unique_input {p q : Nat} {a b : List Statement} {u v : Bytes} {e f : Envelope}
    {xs ys : List (Obligation K)}
    (pa : parse p a u = some e) (pb : parse q b v = some f)
    (ra : Reduce m p a e.parts xs) (rb : Reduce m q b f.parts ys)
    (h : (input p a u e xs).preimage = (input q b v f ys).preimage) :
    p = q ∧ a = b ∧ e.records = f.records ∧ e.parts = f.parts ∧ xs = ys := by
  obtain ⟨rfl, rfl, recs, parts⟩ := binds pa pb h
  rw [← parts] at rb
  exact ⟨rfl, rfl, recs, parts, reduce_unique m p ra rb⟩

/-- A false accepted vote exposes a local failed premise. The first
alternative includes failures in binding the proof to these exact jobs.
The second includes the translation of the modeled walk to a real flat
certificate. This theorem attaches no probability to either event. -/
theorem failure {ss : List Statement} {wire : Bytes}
    (accept : Accepted m rate ss wire)
    (bad : ∃ i : Fin ss.length, ¬ TrueStatement (ss.get i)) :
    ∃ e jobs, parse rate ss wire = some e ∧ Reduce m rate ss e.parts jobs ∧
      m.verifyBody (input rate ss wire e jobs) e.body ∧
      (¬ Realized m jobs ∨
        ∃ (i : Fin ss.length) (j : Fin e.parts.length), i.val = j.val ∧
        Own m rate (ss.get i) (e.parts.get j) ∧ ¬ TrueStatement (ss.get i)) := by
  obtain ⟨e, jobs, read, native, _, checked⟩ := accept
  refine ⟨e, jobs, read, native, checked, ?_⟩
  by_cases ok : Realized m jobs
  · obtain ⟨i, falseVote⟩ := bad
    have all := recover m rate native ok
    have len : i.val < e.parts.length := all.length_eq ▸ i.isLt
    exact .inr ⟨i, ⟨i.val, len⟩, rfl, all.get i.isLt len, falseVote⟩
  · exact .inl ok

/-- The exact missing step from a mathematical opening to a full proof
file with that prefix. The predicate for standalone acceptance is external. -/
def CanSerialize (flat : Nat → Statement → Bytes → Prop) (ss : List Statement)
    (wire : Bytes) : Prop :=
  ∀ e, parse rate ss wire = some e → ∀ s ∈ ss, ∀ p ∈ e.parts, Own m rate s p →
    ∃ tail, (p.reduction ++ tail).length ≤ cap ∧ flat rate s (p.reduction ++ tail)

theorem ordered_children {ss : List Statement} {wire : Bytes}
    (flat : Nat → Statement → Bytes → Prop)
    (body : ∀ e jobs, parse rate ss wire = some e → Reduce m rate ss e.parts jobs →
      m.verifyBody (input rate ss wire e jobs) e.body → Realized m jobs)
    (serialize : CanSerialize m rate flat ss wire) (accept : Accepted m rate ss wire) :
    ∃ e, parse rate ss wire = some e ∧
      List.Forall₂ (fun s p => Own m rate s p ∧
        ∃ tail, (p.reduction ++ tail).length ≤ cap ∧ flat rate s (p.reduction ++ tail))
        ss e.parts := by
  obtain ⟨e, jobs, read, native, _, checked⟩ := accept
  have recovered := recover m rate native (body e jobs read native checked)
  refine ⟨e, read, List.forall₂_iff_get.mpr ⟨recovered.length_eq, ?_⟩⟩
  intro i hs hp
  have ok := recovered.get hs hp
  exact ⟨ok, serialize e read _ (List.get_mem ss ⟨i,hs⟩) _ (List.get_mem e.parts ⟨i,hp⟩) ok⟩

/-- Input to the generation side, before the body exists. -/
def writeInput (ss : List Statement) (ps : List Part)
    (jobs : List (Obligation K)) : Input K :=
  ⟨rate, seedBytes rate ss (recordsWire (writeRecords none (sizes ss) ps)), jobs⟩

def Generated (ss : List Statement) (ps : List Part) (wire : Bytes) : Prop :=
  ∃ mu jobs ws body, plan rate ss = some mu ∧ Ready (slots mu) (sizes ss) ps ∧
    Reduce m rate ss ps jobs ∧ List.Forall₂ (Enforce m.basis) jobs ws ∧
    (1 ≤ active jobs ∧ active jobs ≤ 2^18) ∧
    m.proveBody (writeInput rate ss ps jobs) ws = some body ∧
    body.length ≤ cap ∧ wire = write (sizes ss) ps body

/-- Honest construction from already available child openings. A failed
body prover, including failed grinding, does not meet the premise. -/
theorem assemble {ss : List Statement} {ps : List Part} {mu : Nat}
    (profile : plan rate ss = some mu)
    (dims : Follows m rate mu ss)
    (ready : Ready (slots mu) (sizes ss) ps)
    (children : List.Forall₂ (Own m rate) ss ps)
    (build : ∀ jobs ws, Reduce m rate ss ps jobs →
      List.Forall₂ (Enforce m.basis) jobs ws →
      (1 ≤ active jobs ∧ active jobs ≤ 2^18) →
      ∃ body, m.proveBody (writeInput rate ss ps jobs) ws = some body ∧
        body.length ≤ cap ∧ m.verifyBody (writeInput rate ss ps jobs) body) :
    ∃ wire, Generated m rate ss ps wire ∧ Accepted m rate ss wire := by
  obtain ⟨jobs, reduced, ws, ok⟩ := (forest_iff m rate ss ps).mpr children
  have good := fits m rate reduced profile dims
  obtain ⟨body, writer, short, verify⟩ := build jobs ws reduced ok good
  let wire := write (sizes ss) ps body
  let e : Envelope := ⟨writeRecords none (sizes ss) ps, ps, body⟩
  have h : Reader.read (slots mu) (sizes ss) wire = some e := Reader.roundtrip ready short
  have same : input rate ss wire e jobs = writeInput rate ss ps jobs := by
    rw [input, Reader.raw_prefix h]
    rfl
  refine ⟨wire, ⟨mu, jobs, ws, body, profile, ready, reduced, ok, good, writer, short, rfl⟩,
    e, jobs, (parse_iff ..).mpr ⟨mu, profile, (Reader.read_iff ..).mp h⟩, reduced, good, ?_⟩
  rw [same]
  exact verify

/-- Application meaning is pointwise. Each position retains its own
roster and strict threshold even if the same statement occurs twice. -/
theorem quorum_at {ss : List Statement} {wire : Bytes}
    (accept : Accepted m rate ss wire)
    (exactBody : ∀ e jobs, parse rate ss wire = some e → Reduce m rate ss e.parts jobs →
      m.verifyBody (input rate ss wire e jobs) e.body → Realized m jobs)
    (valid : ∀ s ∈ ss, ∀ p, Own m rate s p → TrueStatement s)
    (i : Fin ss.length) :
    ∃ w : FlatSpec.Witness (ss.get i), ValidFatPointer (ss.get i) w ∧
      2 * totalStake w.roster < 3 * signedStake w.roster := by
  obtain ⟨e, jobs, read, native, _, checked⟩ := accept
  have direct := recover m rate native (exactBody e jobs read native checked)
  have len : i.val < e.parts.length := direct.length_eq ▸ i.isLt
  obtain ⟨w, ok⟩ := valid (ss.get i) (List.get_mem ss i) _ (direct.get i.isLt len)
  exact ⟨w, ok, ok.admission.quorum⟩

end RecursiveV3
