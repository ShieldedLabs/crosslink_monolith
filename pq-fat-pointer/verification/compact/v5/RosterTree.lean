module

public import FullParent

/-!
Translate the roster commitment traversal, including padding to a power of
two, to its independent mathematical definition. Only the two single-block
hashes remain as parameters. Neither their result nor any tree structure
is supplied by a prover.
-/

@[expose] public section
namespace Compact.Portable.Tree
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatProtocol

set_option maxHeartbeats 1500000

variable {H : Type} (k : RustRoster.RosterHash H)

structure HashLaws : Prop where
  leaf (row : Slice U8) (x : Member) (eq : bytes row = x.leafInput) :
    k.leaf row ⦃ d => rootBytes d = x.leaf.val ⦄
  node (a b : Root) (x y : Digest) (left : rootBytes a = x.val)
      (right : rootBytes b = y.val) :
    k.node a b ⦃ d => rootBytes d = (branch x y).val ⦄

theorem width_loop (n w : Usize) (b : n.val ≤ 1024) (j : Nat)
    (p : w.val = 2^j) (hj : j ≤ Nat.clog 2 n.val) :
    RustRoster.width_loop n w ⦃ z => z.val = 2 ^ Nat.clog 2 n.val ⦄ := by
  have lim : Nat.clog 2 n.val ≤ 10 := Nat.clog_le_of_le_pow b
  unfold RustRoster.width_loop
  split
  · have small : w.val < n.val := by scalar_tac
    have lt : j < Nat.clog 2 n.val := by
      by_contra! h
      have : j = Nat.clog 2 n.val := le_antisymm hj h
      rw [this] at p
      exact (Nat.not_le_of_lt small) (p.symm ▸ Nat.le_pow_clog (by decide : 1 < 2) _)
    step as ⟨z,hz⟩
    exact width_loop n z b (j+1) (by rw [hz, p, pow_succ]) lt
  · have large : n.val ≤ w.val := by scalar_tac
    have d : Nat.clog 2 n.val ≤ j := Nat.clog_le_of_le_pow (p ▸ large)
    rw [spec_ok, ← le_antisymm hj d]
    exact p
termination_by Nat.clog 2 n.val - j
decreasing_by omega

theorem width (n : Usize) (b : n.val ≤ 1024) :
    RustRoster.width n ⦃ z => z.val = 2 ^ Nat.clog 2 n.val ⦄ :=
  width_loop n 1#usize b 0 rfl (Nat.zero_le _)

private theorem take_row {m : Nat} (f : Fin m → Octets 56)
    (i : Fin m) :
    (((List.ofFn fun j => (f j).val).flatten).drop (56*i.val)).take 56 = (f i).val := by
  induction m with
  | zero => exact Fin.elim0 i
  | succ m ih =>
    rw [List.ofFn_succ, List.flatten_cons]
    cases i using Fin.cases with
    | zero =>
      rw [Fin.val_zero, Nat.mul_zero, List.drop_zero]
      have e := List.take_left (l₁ := (f 0).val)
        (l₂ := (List.ofFn fun j : Fin m => (f j.succ).val).flatten)
      rwa [(f 0).property] at e
    | succ i =>
      rw [Fin.val_succ, Nat.mul_succ, Nat.add_comm, ← List.drop_drop]
      have e := List.drop_left (l₁ := (f 0).val)
        (l₂ := (List.ofFn fun j : Fin m => (f j.succ).val).flatten)
      rw [(f 0).property] at e
      rw [e]
      exact ih (fun j => f j.succ) i

theorem individual (s : Statement) (r : Roster s) (i : Fin s.seats.val) :
    ((rosterBytes r).drop (56*i.val)).take 56 = (r i).leafInput :=
  take_row (fun j => memberWire (r j)) i

theorem admitted_rows (i : Input) (n : Usize) (eq : n.val = i.s.seats.val) :
    RustRoster.valid_rows i.rows n ⦃ b => b = true ⦄ := by
  have hl : i.rows.val.length = 56 * i.s.seats.val := by
    rw [← bytes_length, i.roster, roster_length]
  apply spec_mono (valid_rows_spec i.rows n (eq ▸ i.admissible.size.2) (by omega))
  intro valid iff
  rw [iff, eq, i.roster]
  constructor
  · intro a ha
    rw [← PilotBridge.stake i.s.encode _ a]
    have e := stake_eq i.s i.r [] ⟨a,ha⟩
    simp only [List.append_nil] at e
    rw [e]
    exact Nat.ne_of_gt (i.admissible.positive _)
  · intro a ha b hb eq
    have e := key_iff i.s i.r [] ⟨a,ha⟩ ⟨b,hb.trans ha⟩
    simp only [List.append_nil] at e
    have ij := i.admissible.distinct (e.mp ((PilotBridge.keys i.s.encode _ a b).mpr eq))
    exact Nat.ne_of_lt hb (congrArg Fin.val ij.symm)

theorem subtree (law : HashLaws k) (i : Input) (d : Nat) (start w : Usize)
    (pow : w.val = 2^d) (fits : start.val + w.val ≤ 1024) :
    RustRoster.subtree k i.rows start w ⦃ z =>
      rootBytes z = (FlatSpec.subtree i.r d start.val).val ⦄ := by
  have hl : i.rows.val.length = 56 * i.s.seats.val := by
    rw [← bytes_length, i.roster, roster_length]
  induction d generalizing start w with
  | zero =>
    have one : w = 1#usize := UScalar.eq_of_val_eq pow
    rw [RustRoster.subtree, ite_eq_left one]
    step as ⟨pos, he⟩
    rw [FlatSpec.subtree]
    split
    · have out : ¬ start.val < i.s.seats.val := by scalar_tac
      rw [dite_eq_right out]
      simp [spec_ok,rootBytes,Array.repeat,padding]
    · have inside : start.val < i.s.seats.val := by scalar_tac
      rw [dite_eq_left inside]
      step as ⟨a, rest, _, len, _, right⟩
      step as ⟨row, b, _, _, left, _⟩
      apply law.leaf
      rw [bytes, left, right, he, List.map_take, List.map_drop]
      simpa only [← i.roster, bytes] using individual i.s i.r ⟨start.val,inside⟩
  | succ d ih =>
    rw [pow_succ] at pow
    have pos := Nat.two_pow_pos d
    have ne : w ≠ 1#usize := by scalar_tac
    rw [RustRoster.subtree, ite_eq_right ne]
    step as ⟨half, hhalf⟩
    have he : half.val = 2^d := by omega
    apply spec_bind (ih start half he (by omega))
    intro left l
    step as ⟨next, hn⟩
    apply spec_bind (ih next half he (by omega))
    intro right r
    rw [FlatSpec.subtree]
    rw [hn, he] at r
    exact law.node left right _ _ l r

theorem digest (law : HashLaws k) (i : Input) :
    RustRoster.roster_root k i.rows ⦃ z => rootBytes z = (rosterDigest i.r).val ⦄ := by
  have hl : i.rows.val.length = 56 * i.s.seats.val := by
    rw [← bytes_length, i.roster, roster_length]
  have cap := i.admissible.size
  unfold RustRoster.roster_root
  step as ⟨n, hn⟩
  have en : n.val = i.s.seats.val := by scalar_tac
  split
  · scalar_tac
  split
  · scalar_tac
  step as ⟨m, me⟩
  split
  · scalar_tac
  apply spec_bind (admitted_rows i n en)
  rintro _ rfl
  simp only [↓reduceIte]
  apply spec_bind (width n (by omega))
  intro w e
  rw [en] at e
  have bound : 2 ^ Nat.clog 2 i.s.seats.val ≤ 2^10 :=
    Nat.pow_le_pow_right (by decide) (Nat.clog_le_of_le_pow cap.2)
  exact subtree k law i _ 0#usize w e (by scalar_tac)

/-- Replace only the roster computation. The two other backend functions
    can share a private representation of their transcript. -/
def install {K T : Type} (old : RustRoster.Kernel K T) : RustRoster.Kernel K T :=
  { old with root := RustRoster.roster_root k }

variable {K T : Type} {base : RustRoster.Kernel K T} {rel : T → List Event → Prop}

/-- The old backend's digest function is unused. Its law is deliberately
    absent from the premises. -/
theorem laws (hash : HashLaws k)
    (reader : ∀ (i : Input), rosterDigest i.r = i.s.rosterRoot →
      base.read i.st i.rows i.hints i.tail ⦃ out => Reads rel out i.events ⦄)
    (algebra : ∀ (i : Input), rosterDigest i.r = i.s.rosterRoot →
      ∀ (t : T) (es : List Event), i.events = some es → rel t es →
      base.equations i.st i.rows i.hints t ⦃ b => b = equations i.s i.r (bytes i.hints) es ⦄) :
    Laws (install k base) rel :=
  ⟨digest k hash, reader, algebra⟩

/-- Single-block application hashes from the independent specification. -/
def referenceHash : RustRoster.RosterHash Unit where
  leaf row := ok (asRoot ⟨ApplicationHash.derive leafDomain (bytes row),
    ApplicationHash.derive_length ..⟩)
  node left right := ok (asRoot ⟨ApplicationHash.derive branchDomain
    (rootBytes left ++ rootBytes right), ApplicationHash.derive_length ..⟩)

theorem reference_laws : HashLaws referenceHash where
  leaf row x eq := by simp only [referenceHash, spec_ok, root_bytes, eq, Member.leaf]
  node a b x y l r := by simp only [referenceHash, spec_ok, root_bytes, l, r, branch]

def interpreted := install referenceHash leanKernel

theorem interpreted_laws : Laws interpreted Eq :=
  laws referenceHash (base := leanKernel) reference_laws lean_laws.reader lean_laws.algebra

theorem mixed (v f : Usize) (params expected : Slice U8) (pin : Bool) (st proof : Slice U8) :
    RustRoster.verify_for interpreted v f params expected pin st proof ⦃ yes =>
      yes = true ↔ CallerCheck.Intended (bytes expected) pin
        (config v f params) ⟨bytes st,bytes proof⟩ ⦄ :=
  CallerCheck.verify_for interpreted_laws v f params expected pin st proof

theorem children (v f : Usize) (args s p t q : Slice U8) :
    RustRoster.check_children interpreted v f args s p t q ⦃ yes =>
      yes = true ↔ Pair.Relation (config v f args) ⟨bytes s, bytes t⟩ ⟨bytes p, bytes q⟩ ⦄ :=
  Pair.translated interpreted_laws v f args s p t q

end Compact.Portable.Tree
