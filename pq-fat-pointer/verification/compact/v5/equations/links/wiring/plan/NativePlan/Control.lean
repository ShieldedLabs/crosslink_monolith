module
public import NativePlan.Batch
@[expose] public section
namespace NativePlan
open FlatProtocol FlatProtocol.Algebra FlatSpec RustEval.Window
noncomputable section

def hostTables (m : RustEval.Window.Machine) : Tables :=
  ⟨gateMap,fun s r hs => NativePlan.evaluate m (inputs s r hs)⟩

theorem hosts (s : Statement) (r : Roster s) (hs : Bytes)
    (m : RustEval.Window.Machine) (host : m = laptopX86 ∨ m = laptopApple) :
    link (hostTables m) (shape s.signers.card) s r hs =
      link Algebra.tables (shape s.signers.card) s r hs := by
  unfold link
  apply FlatLink.read_congr
  intro p es rest hp
  apply FlatLink.read_congr
  intro col es rest hc
  apply FlatLink.read_congr
  intro rs es rest hr
  have hq : (rs.map Round.t).reverse.length = (shape s.signers.card).logCalls := by
    simpa using FlatLink.layer_length _ _ _ _ hr
  have pair := callback s r hs p col _ (FlatLink.many_length _ _ _ _ _ hp)
    (FlatLink.many_length _ _ _ _ _ hc) hq
  rcases host with rfl|rfl
  · simp only [hostTables,Algebra.tables,pair.1]
  · simp only [hostTables,Algebra.tables,pair.2]

/-- The worker script constructs its own schedule for each signer. Equality
holds for every event list, including rejected and partial traces. -/
theorem controller (s : Statement) (r : Roster s) (hs : Bytes) (bound : s.signers.card ≤ 1024)
    (m : RustEval.Window.Machine) (host : m = laptopX86 ∨ m = laptopApple) :
    FlatLink.controller (shape s.signers.card) (NativePlan.evaluate m (inputs s r hs)) =
      link Algebra.tables (shape s.signers.card) s r hs :=
  (FlatLink.controller_correct (hostTables m) _ s r hs (FlatLink.supported _ bound)).trans
    (hosts _ _ _ m host)

/-- The composition replaces the signature-link table only. -/
theorem equations (s : Statement) (r : Roster s) (hs : Bytes)
    (m : RustEval.Window.Machine) (host : m = laptopX86 ∨ m = laptopApple) :
    Algebra.equations (hostTables m) (shape s.signers.card) s r hs =
      Algebra.equations Algebra.tables (shape s.signers.card) s r hs := by
  have same (g : Shape) (n : Nat) :
      compression (hostTables m) g n = compression Algebra.tables g n := rfl
  simp only [Algebra.equations,same,hosts s r hs m host]
end
end NativePlan
