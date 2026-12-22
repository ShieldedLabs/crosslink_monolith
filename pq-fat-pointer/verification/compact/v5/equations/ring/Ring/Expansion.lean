module
public import Ring.Target
@[expose] public section
namespace RustRing
open ScalarBridge Compact.Ring
noncomputable section
local instance : Std.Associative plus := ⟨plus_assoc⟩
local instance : Std.Commutative plus := ⟨plus_comm⟩

theorem frob_horner (n : Nat) (z acc : E) (xs : List E) :
    frob n (hornerWith z acc xs) =
      hornerWith (frob n z) (frob n acc) (xs.map (frob n)) := by
  induction xs with
  | nil => rfl
  | cons c cs ih =>
    simp only [hornerWith, List.foldr_cons, List.map_cons, frob_plus, frob_times] at ih ⊢
    rw [ih]

theorem horner_mul (f z acc : E) (xs : List E) :
    times f (hornerWith z acc xs) =
      hornerWith z (times f acc) (xs.map (times f)) := by
  induction xs with
  | nil => rfl
  | cons c cs ih =>
    simp only [hornerWith, List.foldr_cons, List.map_cons] at ih ⊢
    rw [times_plus, ← times_assoc, ih]

theorem horner_add (xs : List E) (z u v : E) (f g : E → E) :
    hornerWith z (plus u v) (xs.map (fun a => plus (f a) (g a))) =
      plus (hornerWith z u (xs.map f)) (hornerWith z v (xs.map g)) := by
  induction xs with
  | nil => rfl
  | cons c cs ih =>
    simp only [hornerWith, List.map_cons, List.foldr_cons] at ih ⊢
    rw [ih, times_add_left]
    ac_rfl

theorem horner_zero (z : E) (xs : List E) :
    hornerWith z zero (xs.map (fun _ => zero)) = zero := by
  induction xs with
  | nil => rfl
  | cons c cs ih =>
    simp only [hornerWith, List.map_cons, List.foldr_cons] at ih ⊢
    rw [ih, times_comm, times_zero, plus_zero]

def phiDescending : List E → E → E
  | [], _ => zero
  | f :: fs, x => plus (times f (frob (8 * fs.length) x)) (phiDescending fs x)

theorem target_expand (images fs : List E) (z acc : E)
    (fixed : frob (8 * fs.length) z = gen) :
    targetFold images fs z acc =
      plus acc (hornerWith gen zero (images.map (phiDescending fs))) := by
  induction fs generalizing acc z with
  | nil =>
    change acc = plus acc (hornerWith gen zero (images.map (fun _ => zero)))
    rw [horner_zero, plus_zero]
  | cons f fs ih =>
    let n := 8 * fs.length
    have base : frob n (frob 8 z) = gen := by
      rw [frob_comp]
      have idx : 8 + n = 8 * (f :: fs).length := by simp [n, Nat.mul_succ, Nat.add_comm]
      rw [idx]
      exact fixed
    rw [targetFold, ih _ _ base, frob_horner, base, frob_zero, horner_mul, times_zero]
    have h : phiDescending (f :: fs) = fun x => plus (times f (frob n x)) (phiDescending fs x) := rfl
    rw [h]
    rw [← show plus zero zero = zero from plus_zero zero, horner_add]
    simp only [plus_zero, List.map_map, Function.comp_def, plus_assoc, n, Nat.mul_comm]

theorem expanded_target (s f g : Aeneas.Std.Slice E) (fit : f.val.length = 8) :
    Aeneas.Std.WP.spec (ring_target s f g) fun out =>
      out = hornerWith gen zero (s.val.map (fun x => phiDescending f.val.reverse (psiFold zero x g.val))) := by
  apply Aeneas.Std.WP.spec_mono (target s f g (by omega))
  intro out h
  have whole : f.val.take 8 = f.val := List.take_of_length_le (by omega)
  have fixed : frob (8 * f.val.reverse.length) gen = gen := by
    simpa [fit] using generator_fixed
  rw [h, whole, target_expand _ _ _ _ fixed, plus_comm zero, plus_zero, List.map_map]
  rfl

end
end RustRing
