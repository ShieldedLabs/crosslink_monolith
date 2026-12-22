module
public import Ring.Expansion
public import Ring.Coefficients
public import Ring.Basis
@[expose] public section
namespace RustRing
open ScalarBridge Compact.Ring
noncomputable section

local instance : Std.Associative plus := ⟨plus_assoc⟩
local instance : Std.Commutative plus := ⟨plus_comm⟩

theorem psi_step (a x g : E) (gs : List E) :
    psiFold a x (g :: gs) = psiFold (plus a (times g x)) (times x x) gs := rfl

theorem psi_acc (a x : E) (gs : List E) :
    psiFold a x gs = plus a (psiFold zero x gs) := by
  induction gs generalizing a x with
  | nil => exact (plus_zero a).symm
  | cons g gs ih =>
    simp only [psi_step]
    rw [ih (plus a (times g x)), ih (plus zero (times g x)),
      plus_comm zero, plus_zero, plus_assoc]

theorem psi_frob (k : Nat) (a x : E) (g : List E) :
    frob k (psiFold a x g) = psiFold (frob k a) (frob k x) (g.map (frob k)) := by
  induction g generalizing a x with
  | nil => rfl
  | cons c cs ih =>
    simp only [List.map_cons, psi_step, ih, frob_plus, frob_times]

theorem psi_scale (f a x : E) (g : List E) :
    times f (psiFold a x g) = psiFold (times f a) x (g.map (times f)) := by
  induction g generalizing a x with
  | nil => rfl
  | cons c cs ih =>
    simp only [List.map_cons, psi_step, ih, times_plus, ← times_assoc]

theorem psi_power (a x : E) (g : List E) :
    (g.foldl (fun (s,p) b => (plus s (times b p), times p p)) (a,x)).2 =
      frob g.length x := by
  induction g generalizing a x with
  | nil => rfl
  | cons c cs ih =>
    rw [List.foldl_cons, ih, List.length_cons]
    have h := frob_comp cs.length 1 x
    change frob cs.length (times x x) = frob (1 + cs.length) x at h
    simpa only [Nat.add_comm] using h

theorem psi_append (a x : E) (g h : List E) :
    psiFold a x (g ++ h) = psiFold (psiFold a x g) (frob g.length x) h := by
  simp only [psiFold, List.foldl_append]
  rw [← psi_power a x g]

theorem phi_append (f : E) (fs : List E) (x : E) :
    phiDescending (fs ++ [f]) x =
      plus (phiDescending fs (frob 8 x)) (times f x) := by
  induction fs with
  | nil =>
    rw [List.nil_append, phiDescending, phiDescending]
    exact plus_comm _ _
  | cons d ds ih =>
    simp only [List.cons_append, phiDescending, ih, List.length_append, List.length_singleton]
    rw [frob_comp, show 8 + 8 * ds.length = 8 * (ds.length + 1) by omega, plus_assoc]

theorem phi_coefficients (f g : List E) (x : E) (rows : g.length = 8) :
    psiFold zero x (coefficientRows f g) =
      phiDescending f.reverse (psiFold zero x g) := by
  induction f generalizing g x with
  | nil => rfl
  | cons a fs ih =>
    simp only [coefficientRows, List.reverse_cons, phi_append]
    have hpow := psi_frob 8 zero x g
    rw [frob_zero] at hpow
    have hscale := psi_scale a zero x g
    rw [times_zero] at hscale
    rw [psi_append, List.length_map, rows, psi_acc, ih _ _ (by simp [rows]), ← hpow,
      ← hscale, plus_comm]

theorem inner_scalar (acc : E) (xs ys : List E) :
    scalar (innerWeight acc xs ys) =
      FlatProtocol.Algebra.mul (scalar acc) (FlatProtocol.Algebra.eq (xs.map scalar) (ys.map scalar)) := by
  have factor (parts : List E) (v : E) :
      parts.foldl times v = times v (parts.foldl times one) := by
    induction parts generalizing v with
    | nil => exact (times_one _).symm
    | cons x xs ih =>
      rw [List.foldl_cons, List.foldl_cons, ih (times v x), ih (times one x), one_times, times_assoc]
  unfold innerWeight
  rw [factor, times_scalar]
  exact congrArg (FlatProtocol.Algebra.mul (scalar acc)) (eq_correct xs ys)

theorem mapped_frob (xs : List E) (n : Nat) :
    (xs.map (frob n)).map scalar = (xs.map scalar).map (fun x => FlatProtocol.Algebra.frob x n) := by
  simp only [List.map_map, Function.comp_def, scalar_frob]

theorem basis_scalar (q cs xs : List E) (acc : E) (n : Nat) :
    scalar (basisSum q cs acc (xs.map (frob n))) =
      ((cs.zipIdx n).map (fun (c,i) =>
        FlatProtocol.Algebra.mul (scalar c)
          (FlatProtocol.Algebra.eq ((xs.map scalar).map (fun x => FlatProtocol.Algebra.frob x i))
            (q.map scalar)))).foldl (· ^^^ ·) (scalar acc) := by
  induction cs generalizing acc n with
  | nil => rfl
  | cons c cs ih =>
    simp only [basisSum, List.zipIdx_cons, List.map_cons, List.foldl_cons, List.map_map, Function.comp_def,
      frob_comp]
    rw [ih, plus_eq, inner_scalar, mapped_frob]
    simp only [List.map_map, Function.comp_def]

theorem psi_scalar (cs : List E) (acc x : E) (n : Nat) :
    scalar (psiFold acc (frob n x) cs) =
      ((cs.zipIdx n).map fun (c,i) =>
        FlatProtocol.Algebra.mul (scalar c) (FlatProtocol.Algebra.frob (scalar x) i)).foldl (· ^^^ ·) (scalar acc) := by
  induction cs generalizing n acc with
  | nil => rfl
  | cons c cs ih =>
    simp only [List.zipIdx_cons, List.map_cons, List.foldl_cons, psi_step]
    change scalar (psiFold (plus acc (times c (frob n x))) (frob (n+1) x) cs) = _
    rw [ih, plus_eq, times_scalar, scalar_frob]

end
end RustRing
