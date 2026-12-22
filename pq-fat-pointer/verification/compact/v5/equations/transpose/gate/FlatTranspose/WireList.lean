module
public import FlatTranspose.GateLoop
@[expose] public section

namespace FlatTranspose
open ScalarBridge Finset FlatProtocol
noncomputable section

theorem charge_range (w : Weights) (start n : Nat) (f : Nat → Triple) :
    charge w start ((List.range n).map f) =
      ∑ j ∈ range n, product (w (start+j)) (f j) := by
  induction n with
  | zero => rw [sum_range_zero]; simp [charge]
  | succ n ih =>
    rw [List.range_succ, List.map_append, charge_append, ih, sum_range_succ]
    simp only [List.map_cons,List.map_nil,charge_cons,List.length_map,List.length_range]
    simp [charge]

def gateWord (v : Store) (a b num j : Nat) : Triple :=
  let c := 36+num
  let prev := cin v c j
  ⟨v a j + prev,v b j + prev,prev + v c j⟩

def adderList (v : Store) : List Op → List Triple
  | [] => []
  | .mix .. :: rest => adderList v rest
  | .add a b num :: rest => (List.range 32).map (gateWord v a b num) ++ adderList v rest

theorem adder_coverage (v : Store) (w : Weights) (ops : List Op)
    (n : Nat) (h : ordered n ops) :
    32*n + (adderList v ops).length = 10752 ∧
      charge w (32*n) (adderList v ops) = gates w ops v := by
  induction ops generalizing n with
  | nil =>
    simp only [ordered, beq_iff_eq] at h
    simp [h, adderList, charge, gates]
  | cons op rest ih =>
    cases op with
    | mix a b rot =>
      rw [ordered] at h
      simpa only [adderList, gates, gateCost, sum_const_zero, zero_add] using ih n h
    | add a b num =>
      rw [ordered, Bool.and_eq_true, beq_iff_eq] at h
      obtain ⟨rfl,ho⟩ := h
      obtain ⟨hlen,hc⟩ := ih (n+1) ho
      constructor
      · simp only [adderList, List.length_append, List.length_map, List.length_range]
        omega
      · rw [adderList, charge_append, charge_range, List.length_map, List.length_range,
          show 32*n+32=32*(n+1) by omega, hc, gates]
        rfl

def finalGate (s : Nat → Nat) (v : Store) (i j : Nat) : Triple :=
  ⟨0,0,v (s i) j + v (s (i+8)) j + v (28+i) j⟩

def outputList (s : Nat → Nat) (v : Store) (k : Nat) : List Triple :=
  (List.range k).flatMap fun i => (List.range 32).map (finalGate s v i)

theorem output_coverage (s : Nat → Nat) (v : Store) (w : Weights) (k : Nat) :
    (outputList s v k).length = 32*k ∧
    charge w 10752 (outputList s v k) =
      ∑ i ∈ range k, ∑ j ∈ range 32, outputCost w s v i j := by
  induction k with
  | zero =>
    rw [sum_range_zero]
    simp [outputList, charge]
  | succ k ih =>
    have h : outputList s v (k+1) = outputList s v k ++ (List.range 32).map (finalGate s v k) := by
      simp [outputList, List.range_succ]
    rw [h, List.length_append, ih.1, List.length_map, List.length_range, charge_append,
      ih.2, ih.1, charge_range, sum_range_succ _ k]
    simp only [product, finalGate, outputCost, mul_zero, zero_add, Nat.mul_succ,
      show 336*32=10752 by rfl, Nat.mul_comm k 32, and_self]

def wireList (row : Nat → E) (active : E) : List Triple :=
  let v := run 376 tape (inputs row active)
  adderList v tape ++ outputList state v 8

theorem wire_coverage (w : Weights) (row : Nat → E) (active : E) :
    (wireList row active).length = 11008 ∧
      charge w 0 (wireList row active) = forward tape state w row active := by
  let v := run 376 tape (inputs row active)
  have ha := adder_coverage v w tape 0 shape.2.2
  have ho := output_coverage state v w 8
  simp only [Nat.mul_zero, Nat.zero_add] at ha
  change (adderList v tape ++ outputList state v 8).length = _ ∧
      charge w 0 (adderList v tape ++ outputList state v 8) = _
  rw [List.length_append, ha.1, ho.1, charge_append, ha.2, ha.1, Nat.zero_add, ho.2]
  exact ⟨rfl,rfl⟩

end
end FlatTranspose
