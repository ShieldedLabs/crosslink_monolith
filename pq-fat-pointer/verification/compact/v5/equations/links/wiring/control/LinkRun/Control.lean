module
public import LinkRun.Native
@[expose] public section
namespace LinkRun
open FlatProtocol FlatProtocol.Algebra FlatSpec RustEval.Lookup RustEval.Window
noncomputable section

def hostTables (m : Machine) (ps : List Piece) : Tables :=
  ⟨gateMap,fun _ _ _ => LinkRun.evaluate m ps⟩

theorem link_congr (m : Machine) (ps : List Piece) (s : Statement) (r : Roster s) (hs : Bytes)
    (matchInputs : ∀ p col q : Point,
      p.length = (shape s.signers.card).logCalls → col.length = 18 →
      q.length = (shape s.signers.card).logCalls →
      LinkRun.evaluate m ps p col q = linkMap s r hs p col q) :
    link (hostTables m ps) (shape s.signers.card) s r hs =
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
  simp only [hostTables,Algebra.tables,matchInputs _ _ _ (FlatLink.many_length _ _ _ _ _ hp)
    (FlatLink.many_length _ _ _ _ _ hc) hq]

theorem hosts (s : Statement) (r : Roster s) (hs : Bytes) (ps : List Piece)
    (schedule : selected s r hs = ps.map plan)
    (m : Machine) (host : m = laptopX86 ∨ m = laptopApple) :
    link (hostTables m ps) (shape s.signers.card) s r hs =
      link Algebra.tables (shape s.signers.card) s r hs := by
  apply link_congr
  intro p col q hp hc hq
  have pair := callback s r hs ps schedule p col q hp hc hq
  rcases host with rfl|rfl
  · exact pair.1
  · exact pair.2

/-- Equality as partial readers, including early termination, wrong event
kinds, malformed synthetic field values, and the exact unconsumed suffix. -/
theorem controller (s : Statement) (r : Roster s) (hs : Bytes) (ps : List Piece)
    (schedule : selected s r hs = ps.map plan) (bound : s.signers.card ≤ 1024)
    (m : Machine) (host : m = laptopX86 ∨ m = laptopApple) :
    FlatLink.controller (shape s.signers.card) (LinkRun.evaluate m ps) =
      link Algebra.tables (shape s.signers.card) s r hs :=
  (FlatLink.controller_correct (hostTables m ps) _ s r hs (FlatLink.supported _ bound)).trans
    (hosts _ _ _ _ schedule m host)

/-- Replace only link evaluation in the flat equations. Compression uses
the protocol gate table, and the remaining protocol phases are shared. -/
theorem equations (s : Statement) (r : Roster s) (hs : Bytes) (ps : List Piece)
    (schedule : selected s r hs = ps.map plan)
    (m : Machine) (host : m = laptopX86 ∨ m = laptopApple) :
    Algebra.equations (hostTables m ps) (shape s.signers.card) s r hs =
      Algebra.equations Algebra.tables (shape s.signers.card) s r hs := by
  have same (g : Shape) (n : Nat) :
      compression (hostTables m ps) g n = compression Algebra.tables g n := rfl
  simp only [Algebra.equations,same,hosts s r hs ps schedule m host]
end
end LinkRun
