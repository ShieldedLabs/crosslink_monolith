module
public import Lookup.Batch
@[expose] public section
namespace RustEval.Lookup
open FlatProtocol ScalarBridge FatPointer Wiring
open scoped FlatTranspose
noncomputable section

theorem neutral (x : Option Amount) : combine x (some 0) = x ∧ combine (some 0) x = x := by
  cases x <;> simp [combine]

theorem comm (x y : Option Amount) : combine x y = combine y x := by
  cases x <;> cases y <;> simp [combine,add_comm]

theorem assoc (x y z : Option Amount) :
    combine (combine x y) z = combine x (combine y z) := by
  cases x <;> cases y <;> cases z <;> simp [combine,add_assoc]

theorem merge_cons (c : Col → E) (x : Evaluation) (xs : List Evaluation) :
    merge c (x::xs) = combine (checked x c) (merge c xs) := rfl

theorem merge_append (c : Col → E) (xs ys : List Evaluation) :
    merge c (xs ++ ys) = combine (merge c xs) (merge c ys) := by
  induction xs with
  | nil => exact (neutral _).2.symm
  | cons x xs ih => rw [List.cons_append,merge_cons,merge_cons,ih,assoc]

theorem merge_perm (c : Col → E) {xs ys : List Evaluation} (p : xs.Perm ys) :
    merge c xs = merge c ys := by
  induction p with
  | nil => rfl
  | cons _ _ ih => rw [merge_cons,merge_cons,ih]
  | swap x y _ => rw [merge_cons,merge_cons,merge_cons,merge_cons,← assoc,← assoc,
      comm (checked y c) (checked x c)]
  | trans _ _ ih jh => exact ih.trans jh

/-- Every successful partition and every ordering of a parallel reduction.
A failing leaf propagates failure, even if a real worker short-circuits. -/
inductive Reduced (c : Col → E) : List Evaluation → Option Amount → Prop
  | empty : Reduced c [] (some 0)
  | single (t : Evaluation) : Reduced c [t] (checked t c)
  | join {xs ys a b} : Reduced c xs a → Reduced c ys b → Reduced c (xs ++ ys) (combine a b)
  | perm {xs ys a} : xs.Perm ys → Reduced c xs a → Reduced c ys a

theorem merge_reduced (c : Col → E) (xs : List Evaluation) : Reduced c xs (merge c xs) := by
  induction xs with
  | nil => exact .empty
  | cons x xs ih => exact .join (.single x) ih

theorem reduce_unique {c : Col → E} {xs : List Evaluation} {a : Option Amount}
    (h : Reduced c xs a) : merge c xs = a := by
  induction h with
  | empty => rfl
  | single t => exact (neutral _).1
  | join _ _ ih jh => rw [merge_append,ih,jh]
  | perm h _ ih => exact (merge_perm c h).symm.trans ih

theorem fits_shape (s : FlatSpec.Statement) (r : FlatSpec.Roster s) (hs : FlatSpec.Bytes)
    (p q : List E) (ps : List Piece) (schedule : selected s r hs = ps.map plan)
    (hp : p.length = (shape s.signers.card).logCalls)
    (hq : q.length = (shape s.signers.card).logCalls) : ∀ a ∈ ps, fits p q a := by
  let seats := (List.finRange s.seats.val).filter fun i => s.selected i.val
  have nd : seats.Nodup := (List.nodup_finRange _).filter _
  have eq : seats.toFinset = s.signers := by
    ext
    simp [seats, FlatSpec.Statement.signers]
  have num : seats.length = s.signers.card := by rw [←eq,List.toFinset_card_of_nodup nd]
  have bound : 561*s.signers.card ≤ 2^(shape s.signers.card).logCalls := by
    have h : 561*s.signers.card - 1 < 2^((561*s.signers.card-1).log2 + 1) := Nat.lt_log2_self
    apply Nat.le_trans (show 561*s.signers.card ≤ 2^((561*s.signers.card-1).log2 + 1) by omega)
    apply Nat.pow_le_pow_right (by decide)
    exact le_max_right ..
  intro a ha
  have hm : plan a ∈ selected s r hs := schedule.symm ▸ List.mem_map_of_mem ha
  obtain ⟨t,ht,he⟩ := List.mem_map.mp hm
  have hi : t.2 < s.signers.card := by
    rw [← num]
    simpa [seats] using List.snd_lt_of_mem_zipIdx ht
  have hi' : t.2 = a.index := congrArg Prod.snd he
  unfold fits
  rw [hp,hq]
  omega

/-- The schedule premise says that the commands expand to the exact signature
plan in selected-rank order. It does not assume validity or distinctness.
This result concerns represented field values and includes duplicate failure. -/
theorem parallel_correct (s : FlatSpec.Statement) (r : FlatSpec.Roster s) (hs : FlatSpec.Bytes)
    (p q : List E) (c : Col → E) (ps : List Piece)
    (schedule : selected s r hs = ps.map plan)
    (hp : p.length = (shape s.signers.card).logCalls)
    (hq : q.length = (shape s.signers.card).logCalls) :
    ∃ ts, List.Forall₂ (fun a t => execute p q a = Aeneas.Std.Result.ok t) ps ts ∧
      ∀ z, Reduced c ts z ↔
      Algebra.linkMap s r hs (p.map scalar) (columns c) (q.map scalar) = z.map encode := by
  obtain ⟨ts,hr,eq⟩ := complete s r hs p q c ps schedule (fits_shape s r hs p q ps schedule hp hq)
  refine ⟨ts,hr,?_⟩
  intro z
  rw [eq]
  constructor
  · intro red; rw [reduce_unique red]
  · intro h
    have inj : Function.Injective encode := by
      intro x y eq
      apply Prod.ext
      · exact scalar_inj _ _ (congrArg Prod.fst eq)
      · funext b
        apply scalar_inj
        have atB := congrArg (fun t => t.2.get b) eq
        simpa only [encode,Vector.get_eq_getElem,Vector.getElem_ofFn] using atB
    have eq' : merge c ts = z := by
      cases hx : merge c ts <;> cases z <;> simp [hx] at h ⊢
      exact inj h
    rw [← eq']
    exact merge_reduced c ts

end
end RustEval.Lookup
