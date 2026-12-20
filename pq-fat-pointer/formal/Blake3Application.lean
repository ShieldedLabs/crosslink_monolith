module

public import Blake3Agreement
public import FlatTrace

/-!
# The application uses only the specified BLAKE3 calls

The following equations discharge the size and offset checks at each
primitive call site, including the mathematical signing model. The final
result characterizes an entire disclosed vote by the answers of the direct
compressor. Its input requests are still those of the Lean plan.
-/

@[expose] public section
namespace Blake3Application
open SignatureSpec FlatSpec

theorem identity (v : Vote) :
    Blake3Chunk.derive voteDomain (voteWire v).val = some v.identity.val := by
  rw [Blake3Agreement.derive, ite_eq_left ⟨by rw [ApplicationTrace.domains.1]; decide,
    by rw [(voteWire v).property]; decide⟩]
  rfl

theorem message (v : Vote) (key : Octets 48) :
    Blake3Chunk.keyed v.identity.val key.val = some (v.message key).val :=
  Blake3Agreement.keyed_zero _ _ v.identity.property (by rw [key.property]; decide)

theorem leaf (m : Member) :
    Blake3Chunk.derive leafDomain m.leafInput = some m.leaf.val := by
  rw [Blake3Agreement.derive, ite_eq_left ⟨by rw [ApplicationTrace.domains.2.1]; decide,
    by rw [m.leafInput_length]; decide⟩]
  rfl

theorem branch (l r : FlatSpec.Digest) :
    Blake3Chunk.derive branchDomain (l.val ++ r.val) = some (FlatSpec.branch l r).val := by
  rw [Blake3Agreement.derive, ite_eq_left ⟨by rw [ApplicationTrace.domains.2.2.1]; decide,
    by rw [List.length_append, l.property, r.property]; decide⟩]
  rfl

theorem tweak {n : Nat} (p : Octets 32) (a : Address) (bs : Octets n) (h : n ≤ 64) :
    Blake3Chunk.keyed p.val bs.val a.counter = some (SignatureSpec.tweak p a bs h).val := by
  rw [Blake3Agreement.keyed, ite_eq_left
    ⟨p.property, by rw [bs.property]; omega, a.counter_bounds.2.1⟩]
  rfl

theorem messageHash {n : Nat} (p r : Octets 32) (bs : Octets n) (h : n ≤ 1024) :
    let key := SignatureSpec.tweak p .kMsg r (by decide)
    Blake3Chunk.keyed key.val bs.val = some (SignatureSpec.messageHash p r bs h).val :=
  Blake3Agreement.keyed_zero _ _ (SignatureSpec.tweak p .kMsg r (by decide)).property
    (by rw [bs.property]; exact h)

open SignatureSpec.Signing

theorem prf {n : Nat} (key : Octets 32) (a : SignAddress) (bs : Octets n) (h : n ≤ 64) :
    Blake3Chunk.keyed key.val bs.val a.counter = some (Signing.prf key a bs h).val := by
  rw [Blake3Agreement.keyed, ite_eq_left
    ⟨key.property, by rw [bs.property]; omega, a.counter_bounds.2.1⟩]
  rfl

theorem salt (seed : Seed) (msg random : Octets 32) :
    let subkey := Signing.prf (secretPart seed) .subkey (publicPart seed) (by decide)
    let key := Signing.prf subkey .saltKey random (by decide)
    Blake3Chunk.keyed key.val msg.val = some (deriveSalt seed msg random).val := by
  let subkey := Signing.prf (secretPart seed) .subkey (publicPart seed) (by decide)
  let key := Signing.prf subkey .saltKey random (by decide)
  exact Blake3Agreement.keyed_zero key.val msg.val key.property (by rw [msg.property]; decide)

open HashTranscript

/-- Take the plan's next padded input and answer it with the direct,
seven-round compressor, without using the schedule or its carries. -/
def answer (b : FatPointer.Blake3.Block) : Blake3Chunk.CV :=
  Blake3Chunk.compress b.key b.message b.control[0] b.control[1] b.control[2] b.control[3]

variable {α : Type}

def run : Plan α → List Call × α
  | .done out => ([], out)
  | .ask b next =>
    let rest := run (next (answer b))
    (⟨b, answer b⟩ :: rest.1, rest.2)

theorem run_eq (p : Plan α) : run p = (p.calls, p.eval) := by
  induction p with
  | done x => rfl
  | ask b next ih =>
    rw [run, ih, Plan.calls, Plan.eval, Call.honest]
    unfold answer
    rw [← Blake3Agreement.compression]

/-- Exact answer list and result for an arbitrary adaptive plan.
Checking all equations fixes the carry words as well as the answers. -/
theorem checks (p : Plan α) (rs : List Row) (out : α) :
    p.Checks rs out ↔ rs = (run p).1.map Call.fill ∧ out = (run p).2 := by
  rw [Plan.checks_iff, run_eq]
  rfl

theorem valid (s : Statement) (w : Witness s) :
    (run (FlatTrace.program s w)).2 = true ↔ ValidFatPointer s w := by
  simp only [run_eq, FlatTrace.program_eval, checkWitness_iff]

/-- All disclosed rows pass in order exactly for a valid vote with
the direct BLAKE3 answers and the corresponding unique carry words.
This requires the full witness and does not verify a compact proof. -/
theorem flat (s : Statement) (w : Witness s) (rs : List Row) :
    (FlatTrace.program s w).Checks rs true ↔
      rs = (run (FlatTrace.program s w)).1.map Call.fill ∧ ValidFatPointer s w := by
  rw [checks, eq_comm (a := true), valid]

end Blake3Application
