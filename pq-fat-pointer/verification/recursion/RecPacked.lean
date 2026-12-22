module

public import RecSuffix

/-!
# Accounting for the bytes read from the front

A literal count of the native verifier's reads. Sizes include the 24-byte
nonce at each grinding check. Samples drawn from the sponge consume no
bytes on the wire. The model is shared by the flat and parent stacks.
Correspondence of the read schedule with all executions is still open.
-/

@[expose] public section
namespace RecursiveV3.Packed
open FlatSpec Schedule Capacity

def callLog (calls : Nat) := max 10 (logCeil calls)
def blockLog (calls : Nat) := max 10 (callLog calls - 4)
def groups (calls : Nat) :=
  let k := 2 ^ blockLog calls
  (calls+k-1)/k
def high (calls : Nat) := logCeil (3*groups calls)
def mu (calls : Nat) := blockLog calls + 6 + high calls

theorem block_log (calls : Nat) : blockLog calls = max 10 (logCeil calls - 4) := by
  unfold blockLog callLog
  omega

theorem stack_mu (n : Nat) : mu (n*561) = (stack n).mu := by
  simp only [mu, high, groups, block_log, stack]

theorem ceiling_lower (n : Nat) : n ≤ 2 ^ logCeil n := by
  unfold logCeil
  split
  · simpa using (show n ≤ 1 from ‹_›)
  · have := Nat.lt_log2_self (n := n-1)
    omega

theorem ceiling_upper {n k : Nat} (le : n ≤ 2^k) : logCeil n ≤ k := by
  unfold logCeil
  split
  · exact Nat.zero_le _
  · have lt := (Nat.log2_lt (by omega : n-1 ≠ 0)).mpr (show n-1 < 2^k by omega)
    omega

theorem group_limit (calls : Nat) : groups calls ≤ 16 := by
  have upper : logCeil calls ≤ blockLog calls + 4 := by rw [block_log]; omega
  have cap := (ceiling_lower _).trans (Nat.pow_le_pow_right (by decide : 0 < 2) upper)
  rw [Nat.pow_add] at cap
  apply (Nat.div_le_iff_le_mul (by exact Nat.two_pow_pos (blockLog calls))).mpr
  omega

theorem dimensions {calls : Nat} (size : calls ≤ 2^20) :
    callLog calls ≤ 20 ∧ high calls ≤ 6 ∧ 16 ≤ mu calls ∧ mu calls ≤ 28 := by
  have log : callLog calls ≤ 20 := by
    unfold callLog
    exact max_le (by decide) (ceiling_upper size)
  have h : high calls ≤ 6 := ceiling_upper (by have := group_limit calls; omega)
  refine ⟨log, h, ?_⟩
  unfold mu blockLog
  omega

/-- Three scalars per call round, two per gate or word round and the
opening values. The first out-of-domain evaluation is counted here. -/
def beforeWhir (calls : Nat) : Nat :=
  let gkr := 2*14 + 3 + 2 + 2*8 + 64
  let packing := 2*high calls + 64
  let links := 2*callLog calls + 32
  1 + 3*callLog calls + gkr + packing + links + groups calls

/-- Six base folds, four per nonfinal message thereafter, and a tail
of two to five remaining variables. -/
def residual (m : Nat) := m - (6 + 4*slots m)

/-- Two scalars per fold including the tail, one outside value per
nonfinal level, one nonce per level, and the transmitted residual. -/
def whirScalars (m : Nat) : Nat :=
  2*m + slots m + (slots m+1) + 2^residual m

/-- The root and every next root are 32-byte digests. -/
def front (calls : Nat) : Nat :=
  let m := mu calls
  32 * (slots m+1) + 24 * (beforeWhir calls + whirScalars m)

def childBytes (seats signers : Nat) : Nat :=
  52*seats + 80*signers + front (561*signers)

theorem front_bound {calls : Nat} (size : calls ≤ 2^20) : front calls ≤ 10776 := by
  obtain ⟨log, h, lo, hi⟩ := dimensions size
  have g := group_limit calls
  have k : slots (mu calls) ≤ 5 := by unfold slots; omega
  have r : residual (mu calls) ≤ 5 := by unfold residual slots; omega
  have p := Nat.pow_le_pow_right (by decide : 0 < 2) r
  unfold front beforeWhir whirScalars
  dsimp only
  omega

theorem child_bound {s : Statement} (screen : FlatContract.screen s = true) :
    childBytes s.seats.val (count s) ≤ 145944 := by
  have seats := ((FlatContract.screen_iff s).mp screen).1.2.2.1
  have n : count s ≤ 1024 := by
    simpa [count] using List.length_filter_le s.selected (List.range 1024)
  have cap := front_bound (by omega : 561*count s ≤ 2^20)
  unfold childBytes
  omega

theorem full_example : childBytes 1024 1024 = 145504 := by decide

variable {K : Type} [Field K]

/-- A separate obligation on successful native replays. It refers only
to a byte count, with no assumption about any private opening. -/
def Reads (m : Model K) (rate : Nat) (ss : List Statement) : Prop :=
  ∀ s ∈ ss, ∀ pre vs jobs, defer (m.replay rate s pre) vs = some jobs →
    pre.length = childBytes s.seats.val (count s)

/-- Actual child bytes can now be built without a separate premise
about the 1 MiB cap. Native reading and the public schedule are explicit. -/
theorem complete (m : Model K) {rate dim : Nat} {ss : List Statement} (s : Statement)
    (p : Part) (profile : plan rate ss = some dim) (mem : s ∈ ss)
    (read : Reads m rate ss) (dims : Follows m rate dim ss) (direct : Own m rate s p) :
    ∃ vs jobs ws, p.scalars = cells m.scalar vs ∧
      defer (m.replay rate s p.reduction) vs = some jobs ∧
      List.Forall₂ (Enforce m.basis) jobs ws ∧
      standalone m.basis (m.replay rate s p.reduction) ws ∧
      Tokens.read (Suffix.widths jobs) (p.reduction ++ Suffix.encode jobs ws) =
        some (Suffix.chunks jobs ws, p.reduction) ∧
      (p.reduction ++ Suffix.encode jobs ws).length ≤ 665496 ∧
      (p.reduction ++ Suffix.encode jobs ws).length ≤ cap := by
  obtain ⟨_, allowed, valid⟩ := (plan_iff ..).mp profile
  obtain ⟨ws, good, values⟩ := direct
  let vs := collect m.basis (m.replay rate s p.reduction) ws
  obtain ⟨jobs, d, g⟩ := (discharge_iff m.basis _ vs ws).mpr ⟨good, rfl⟩
  obtain ⟨exactBytes, size⟩ := Suffix.rebuild g p.reduction
  have short := (read s mem _ _ _ d).trans_le (child_bound (valid s mem).1)
  have bound := size.trans (Capacity.child_bound allowed (dims s mem _ _ _ d)).2.2
  refine ⟨vs, jobs, ws, values, d, g, good, exactBytes, ?_⟩
  rw [List.length_append, cap]
  omega

/-- Require the flat verifier to accept a replay completed with the
constructed bytes when the standalone walk and the paired equations
hold. This states the missing native correspondence explicitly. -/
def NativeBridge (m : Model K) (rate : Nat) (flat : Nat → Statement → Bytes → Prop)
    (ss : List Statement) : Prop :=
  ∀ s ∈ ss, ∀ pre vs jobs ws, defer (m.replay rate s pre) vs = some jobs →
    List.Forall₂ (Enforce m.basis) jobs ws →
    standalone m.basis (m.replay rate s pre) ws →
    Tokens.read (Suffix.widths jobs) (pre ++ Suffix.encode jobs ws) =
      some (Suffix.chunks jobs ws, pre) →
    (pre ++ Suffix.encode jobs ws).length ≤ cap →
    flat rate s (pre ++ Suffix.encode jobs ws)

theorem serialize (m : Model K) {rate dim : Nat} {ss : List Statement} {wire : Bytes}
    (flat : Nat → Statement → Bytes → Prop) (profile : plan rate ss = some dim)
    (read : Reads m rate ss) (dims : Follows m rate dim ss)
    (native : NativeBridge m rate flat ss) :
    CanSerialize m rate flat ss wire := by
  intro e _ s hs p _ own
  obtain ⟨vs, jobs, ws, _, d, g, good, exactBytes, _, short⟩ :=
    complete m s p profile hs read dims own
  exact ⟨_, short, native s hs _ vs jobs ws d g good exactBytes short⟩

omit [Field K] in
/-- A checked parent uses the same stack, without a roster or hint
prefix. Its own WHIR instance has a new schedule derived from the total
number of child calls. -/
theorem body_bound {rate calls : Nat} {jobs : List (Obligation K)}
    (size : calls ≤ 2^18) (h : Allowed rate (mu calls))
    (dims : Scheduled rate (mu calls) jobs) :
    front calls + pathBudget jobs ≤ 530328 := by
  have prefixSize := front_bound (show calls ≤ 2^20 by omega)
  have suffixSize := (Capacity.child_bound h dims).2.2
  omega

end RecursiveV3.Packed
