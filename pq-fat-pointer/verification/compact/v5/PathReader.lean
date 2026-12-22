module
public import PathCount
public import PathWords

/-! The production path loop uses one append contract. PathVector proves
it for Rust Vec::push throughout the bounded domain. The list implementation
also runs directly. -/
@[expose] public section
namespace Compact.Portable.PathReader
open Aeneas Aeneas.Std Aeneas.Std.Result Aeneas.Std.WP RustPilot
open FlatSpec FlatProtocol PathWords PathCount

set_option maxHeartbeats 1200000
set_option maxRecDepth 2048

structure Path where
  key : List Nat
  digest : List Nat
  messages : List (List Nat)

def decode (key : Bytes) (hint : Bytes) : Path :=
  ⟨keyWords key, digestWords hint, messageWords hint⟩

def model (rows hints : Bytes) (indices : List Nat) (start : Nat) : List Path :=
  (indices.zipIdx start).map fun (i,j) =>
    decode (rows.drop (56*i)) (hints.drop (80*j))

def Appends {S : Type} (sink : RustPaths.Sink S) (view : S → List Path) : Prop :=
  ∀ out key digest messages, sink.push_path out key digest messages ⦃ out' =>
    view out' = view out ++ [⟨limbs key, limbs digest, messages.val.map limbs⟩] ⦄

/-- Native vectors have a finite capacity. Only the states before an
    actual append need room for one more output. -/
def AppendsBelow {S : Type} (sink : RustPaths.Sink S) (view : S → List Path)
    (bound : Nat) : Prop :=
  ∀ out key digest messages, (view out).length < bound →
    sink.push_path out key digest messages ⦃ out' =>
      view out' = view out ++ [⟨limbs key, limbs digest, messages.val.map limbs⟩] ⦄

def adapter : RustPaths.Sink (List Path) where
  push_path out key digest messages :=
    ok (out ++ [⟨limbs key, limbs digest, messages.val.map limbs⟩])

theorem appends : Appends adapter id := by
  intro out key digest messages
  simp [adapter, spec_ok]

/-- Invariant: k is the next hint ordinal and the suffix of the bitmap
    selects exactly the remaining slots. No obligation is placed on the
    contents of keys or hints. -/
theorem loop_bounded {S : Type} (sink : RustPaths.Sink S) (view : S → List Path)
    (bound : Nat) (push : AppendsBelow sink view bound) (out : S) (n : Usize) (b : Bitmap)
    (rows hints : Slice U8) (i k : Usize) (hn : n.val ≤ 1024)
    (hi : i.val ≤ n.val) (hk : k.val ≤ i.val)
    (rsize : rows.val.length = 56 * n.val)
    (room : (view out).length + (marked b i.val n.val).length ≤ bound)
    (hsize : hints.val.length = 80 * (k.val + (marked b i.val n.val).length)) :
    RustPaths.read_loop sink out n b rows hints i k ⦃ result =>
      view result = view out ++ model (bytes rows) (bytes hints)
        (marked b i.val n.val) k.val ⦄ := by
  rw [RustPaths.read_loop]
  split
  · have lt : i.val < n.val := by scalar_tac
    rw [PathCount.cons b _ _ lt] at room hsize ⊢
    apply spec_bind (selected b i)
    intro x hx
    subst x
    split
    · rename_i sel
      simp only [sel, ite_true, List.length_cons] at room hsize
      rw [RustPaths.ROW, RustPaths.HINT]
      step as ⟨ri,hri⟩
      step as ⟨pair,_,_,_,hrow⟩
      obtain ⟨_, row⟩ := pair
      step as ⟨si,hsi⟩
      step as ⟨pair,_,_,_,hslot⟩
      obtain ⟨_, slot⟩ := pair
      dsimp only at hrow hslot
      have rk : 48 ≤ row.val.length := by rw [hrow, List.length_drop]; scalar_tac
      have sh : 80 ≤ slot.val.length := by rw [hslot, List.length_drop]; scalar_tac
      have haspec := key row rk
      step as ⟨a,ha⟩
      have hdspec := digest slot (by omega)
      step as ⟨d,hd⟩
      have hmspec := messages slot sh
      step as ⟨m,hm⟩
      have hpspec := push out a d m (by omega)
      step as ⟨out',hp⟩
      step as ⟨k',hk'⟩
      step as ⟨i',hi'⟩
      apply spec_mono (loop_bounded sink view bound push out' n b rows hints i' k' hn
        (by scalar_tac) (by scalar_tac) rsize
        (by simp [hi', hp]; omega) (by simp [hi', hk']; omega))
      intro result hr
      simp [hr, hp, ha, hd, hm, model, decode, hrow, hslot,
        hi', hk', hri, hsi, bytes, List.map_drop]
    · rename_i skipped
      simp only [skipped, Bool.false_eq_true, ite_false] at room hsize
      simp only [bind_ok]
      step as ⟨i',hi'⟩
      apply spec_mono (loop_bounded sink view bound push out n b rows hints i' k hn
        (by scalar_tac) (by scalar_tac) rsize
        (by simpa [hi'] using room) (by simpa [hi'] using hsize))
      intro result hr
      simp [hr, hi']
  · have eq : n.val = i.val := by scalar_tac
    simp [spec_ok, marked, eq, model]
termination_by n.val - i.val
decreasing_by all_goals scalar_tac

theorem loop {S : Type} (sink : RustPaths.Sink S) (view : S → List Path)
    (push : Appends sink view) (out : S) (n : Usize) (b : Bitmap)
    (rows hints : Slice U8) (i k : Usize) (hn : n.val ≤ 1024)
    (hi : i.val ≤ n.val) (hk : k.val ≤ i.val)
    (rsize : rows.val.length = 56 * n.val)
    (hsize : hints.val.length = 80 * (k.val + (marked b i.val n.val).length)) :
    RustPaths.read_loop sink out n b rows hints i k ⦃ result =>
      view result = view out ++ model (bytes rows) (bytes hints)
        (marked b i.val n.val) k.val ⦄ := by
  exact loop_bounded sink view ((view out).length + (marked b i.val n.val).length)
    (fun state a d m _ => push state a d m) out n b rows hints i k hn hi hk rsize
    (Nat.le_refl _) hsize

end Compact.Portable.PathReader
