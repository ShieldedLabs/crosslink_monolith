module
public import Std

/-!
Direct extension-pair emission for signer rows. Slots and dot publications
use the original gate order. This file treats every operand as three
arbitrary limbs and makes no assumptions about which values are Boolean.
-/
@[expose] public section
namespace Compact.Emission

abbrev Word := UInt64 × UInt64 × UInt64
abbrev Gate := Word × Word
abbrev Ticket := Gate × Nat
abbrev Operand := Word × Nat

def low (x : Word) := (x.1 &&& 1).toUInt8

theorem low_exact (x : Word) :
    low x = if x.1.toNat.testBit 0 then 1 else 0 := by
  apply UInt8.toNat_inj.mp
  simp only [low, UInt64.toNat_toUInt8, UInt64.toNat_and, Nat.testBit_zero,
    show (1 : UInt64).toNat = 2 ^ 1 - 1 from rfl, Nat.and_two_pow_sub_one_eq_mod]
  split <;> simp_all

variable {α β : Type}

/-- The last half-empty pair is completed with its own first element. -/
def pad (xs : List α) : List α :=
  if h : xs.length % 2 = 1 then
    xs ++ [xs.getLast (by intro e; simp [e] at h)]
  else xs

theorem pad_size (xs : List α) :
    (pad xs).length = xs.length + xs.length % 2 ∧ (pad xs).length % 2 = 0 := by
  unfold pad
  split
  · simp only [List.length_append,List.length_cons,List.length_nil]
    omega
  · omega

theorem pad_map (xs : List α) (f : α → β) :
    pad (xs.map f) = (pad xs).map f := by
  unfold pad
  by_cases h : xs.length % 2 = 1 <;> simp [h]

@[simp] theorem mem_pad (xs : List α) (x : α) : x ∈ pad xs ↔ x ∈ xs := by
  unfold pad
  split
  · simp only [List.mem_append,List.mem_singleton]
    exact ⟨fun h => h.elim id (fun e => e.symm ▸ List.getLast_mem _), Or.inl⟩
  · rfl

theorem pad_idx (xs : List Nat) (x : Nat) (hx : x ∈ xs) :
    (pad xs).idxOf x = xs.idxOf x := by
  unfold pad
  split
  · rw [List.idxOf_append,ite_eq_left hx]
  · rfl

/-- Both lists are first-occurrence source positions, before pair padding. -/
structure Layout where
  wide : List Nat
  small : List Nat
deriving Repr

namespace Layout

def cut (p : Layout) := (pad p.wide).length
def picks (p : Layout) := pad p.wide ++ pad p.small

/-- Structural conditions on flattened picks from Shared::from_keys. -/
structure Valid (p : Layout) (n : Nat) : Prop where
  wide : p.wide.Nodup
  small : p.small.Nodup
  disjoint : ∀ x ∈ p.small, x ∉ p.wide
  source : ∀ x ∈ p.picks, x < 2*n
  capacity : p.picks.length ≤ 2*n
  gates : n ≤ 32767

def skip := 65535

/-- Only the first occurrence owns a destination. The duplicate introduced
    by padding has no writer until finish. -/
def destination (p : Layout) (x : Nat) : Nat :=
  if x ∈ p.picks then p.picks.idxOf x else skip

variable {p : Layout} {n : Nat}

theorem destination_size (h : p.Valid n) {x : Nat} (hx : x ∈ p.picks) :
    p.destination x < p.picks.length ∧ p.destination x < skip ∧
      (p.destination x).toUInt16.toNat = p.destination x := by
  have bound := List.idxOf_lt_length_of_mem hx
  have cap := h.capacity
  have size := h.gates
  rw [destination,ite_eq_left hx,UInt16.toNat_ofNat', Nat.mod_eq_of_lt
    (show p.picks.idxOf x < 65536 by omega)]
  exact ⟨bound, by unfold skip; omega, rfl⟩


/-- Flatten the two destination bands and leave the entry unchanged on
    repeated picks, just as in the first-occurrence compilation pass. -/
def insert (table : Nat → Nat) (e : Nat × Nat) : Nat → Nat :=
  fun x => if x = e.1 ∧ table x = skip then e.2 else table x

def compile (p : Layout) : Nat → Nat :=
  p.picks.zipIdx.foldl insert (fun _ => skip)

private theorem first (xs : List Nat) (start : Nat) (s : Nat → Nat) (x : Nat)
    (bound : start + xs.length ≤ skip) :
    (xs.zipIdx start).foldl insert s x =
      if s x = skip ∧ x ∈ xs then start + xs.idxOf x else s x := by
  induction xs generalizing start s with
  | nil => simp
  | cons a xs ih =>
    rw [List.length_cons] at bound
    rw [List.zipIdx_cons,List.foldl_cons,ih _ _ (by omega)]
    have free : start ≠ skip := by omega
    by_cases same : x = a
    · subst a
      by_cases used : s x = skip <;> simp [insert,used,free]
    · have other : a ≠ x := Ne.symm same
      simp [insert,same,List.idxOf_cons,other]
      split <;> omega

theorem compiled (h : p.Valid n) : p.compile = p.destination := by
  have := h.capacity
  have := h.gates
  funext x
  rw [compile,first _ _ _ _ (by unfold skip; omega)]
  simp [destination]

def wire (p : Layout) (i : Nat) : Nat := (p.compile i).toUInt16.toNat

theorem wire_eq (h : p.Valid n) : p.wire = p.destination := by
  funext i
  rw [wire,compiled h]
  by_cases picked : i ∈ p.picks
  · exact (destination_size h picked).2.2
  · rw [destination,ite_eq_right picked]
    rfl

/-- Every odd-length list actually sets its duplicate flag. -/
theorem odd_copy {xs : List Nat} (odd : xs.length % 2 = 1) :
    let i := xs.length
    ∃ h : i < (pad xs).length, (pad xs).idxOf (pad xs)[i] < i := by
  have live : xs.length < (pad xs).length := by rw [(pad_size xs).1,odd]; omega
  refine ⟨live,?_⟩
  have member := (mem_pad xs _).mp (List.getElem_mem live)
  rw [pad_idx _ _ member]
  exact List.idxOf_lt_length_of_mem member

/-- The only repeated entry inside either list is a final copy of the
    preceding entry. These are exactly the three duplicate-guard checks. -/
theorem repeated {xs : List Nat} (unique : xs.Nodup) {i : Nat}
    (valid : i < (pad xs).length) (again : (pad xs).idxOf (pad xs)[i] ≠ i) :
    i + 1 = (pad xs).length ∧ i ≠ 0 ∧ (pad xs)[i-1]? = some (pad xs)[i] := by
  by_cases live : i < xs.length
  · have orig : (pad xs)[i] = xs[i] := by
      unfold pad
      split
      · exact List.getElem_append_left live
      · rfl
    rw [orig,pad_idx xs _ (List.getElem_mem live),unique.idxOf_getElem] at again
    contradiction
  have size := (pad_size xs).1
  have odd : xs.length % 2 = 1 := by omega
  have eq : i = xs.length := by omega
  refine ⟨by omega, by omega, ?_⟩
  subst i
  have pos : xs.length - 1 < xs.length := by omega
  have last : (pad xs)[xs.length] = xs[xs.length-1] := by
    simp [pad,odd,List.getLast_eq_getElem]
  rw [last,List.getElem?_eq_getElem (by omega)]
  simp only [pad,dite_true,odd]
  exact congrArg some (List.getElem_append_left pos)

theorem distinct {x y : Nat} (same : p.destination x = p.destination y)
    (live : p.destination x ≠ skip) : x = y := by
  have hx : x ∈ p.picks := by
    apply Classical.byContradiction
    intro absent
    simp [destination,absent] at live
  have hy : y ∈ p.picks := by
    apply Classical.byContradiction
    intro absent
    rw [same] at live
    simp [destination,absent] at live
  rw [destination,destination,ite_eq_left hx,ite_eq_left hy] at same
  have e := congrArg (fun j => p.picks[j]?) same
  simpa only [List.getElem?_eq_getElem (List.idxOf_lt_length_of_mem hx),
    List.getElem?_eq_getElem (List.idxOf_lt_length_of_mem hy), List.getElem_idxOf,
    Option.some.injEq] using e

theorem wide_slot (h : p.Valid n) (i : Nat) (hi : i < p.wide.length) :
    p.destination p.wide[i] = i ∧ i < p.cut := by
  have m := List.getElem_mem hi
  have w := (mem_pad p.wide _).mpr m
  have a : p.wide[i] ∈ p.picks := List.mem_append_left _ w
  rw [destination,ite_eq_left a,picks,List.idxOf_append,ite_eq_left w,
    pad_idx _ _ m,h.wide.idxOf_getElem]
  exact ⟨rfl, by rw [cut,(pad_size _).1]; omega⟩

theorem small_slot (h : p.Valid n) (i : Nat) (hi : i < p.small.length) :
    p.destination p.small[i] = p.cut + i := by
  have m := List.getElem_mem hi
  have w : p.small[i] ∉ pad p.wide := by simpa using h.disjoint _ m
  have a : p.small[i] ∈ p.picks := List.mem_append_right _ ((mem_pad _ _).mpr m)
  rw [destination,ite_eq_left a,picks,List.idxOf_append,ite_eq_right w,
    pad_idx _ _ m,h.small.idxOf_getElem, Nat.add_comm]
  rfl

end Layout

/-- A dot issues from the head of its own range. Dots may interleave
    arbitrarily. Ordinary gates can be singleton ranges. -/
inductive Interleave : List (List Ticket) → List Ticket → Prop
  | done {qs} (empty : qs.flatten = []) : Interleave qs []
  | issue {before after q e out}
      (rest : Interleave (before ++ q :: after) out) :
      Interleave (before ++ (e :: q) :: after) (e :: out)

theorem Interleave.perm {qs out} (steps : Interleave qs out) :
    out.Perm qs.flatten := by
  induction steps with
  | done h => rw [h]
  | @issue before after q e out rest ih =>
    simp only [List.flatten_append,List.flatten_cons,List.cons_append] at ih ⊢
    exact (ih.cons e).trans List.perm_middle.symm

/-- Publication in circuit order fixes each dot range. Advancing another
    dot early does not advance this range. -/
def queues (start : Nat) : List (List Gate) → List (List Ticket)
  | [] => []
  | g :: rest => g.zipIdx start :: queues (start + g.length) rest

theorem queues_flatten (start : Nat) (gs : List (List Gate)) :
    (queues start gs).flatten = gs.flatten.zipIdx start := by
  induction gs generalizing start with
  | nil => rfl
  | cons g gs ih =>
    rw [queues,List.flatten_cons,ih,List.flatten_cons,List.zipIdx_append]

def dense (gs : List Gate) : List Word := gs.flatMap fun g => [g.1,g.2]
def operands (e : Ticket) : List Operand := [(e.1.1, 2*e.2), (e.1.2, 2*e.2+1)]

theorem dense_size (gs : List Gate) : (dense gs).length = 2*gs.length := by
  induction gs with
  | nil => rfl
  | cons g gs ih =>
    simp only [dense,List.flatMap_cons,List.length_append,List.length_cons,List.length_nil] at *
    omega

theorem flatten_pairs (gs : List Gate) (start : Nat) :
    (gs.zipIdx start).flatMap operands = (dense gs).zipIdx (2*start) := by
  induction gs generalizing start with
  | nil => rfl
  | cons g gs ih =>
    rw [List.zipIdx_cons,List.flatMap_cons,ih]
    rw [show 2 * (start + 1) = 2*start+1+1 by omega]
    rfl

theorem operand_order {gs : List (List Gate)} {out : List Ticket}
    (steps : Interleave (queues 0 gs) out) :
    (out.flatMap operands).Perm (dense gs.flatten).zipIdx := by
  have p := steps.perm
  rw [queues_flatten] at p
  have h := p.flatMap_right operands
  rw [flatten_pairs] at h
  exact h

/-- Equal-valued and zero operands still occupy separate source positions.
    Every index is issued once, including those without a destination. -/
theorem coverage {gs : List (List Gate)} {out : List Ticket}
    (steps : Interleave (queues 0 gs) out) :
    ((out.flatMap operands).map Prod.snd).Perm (List.range (2 * gs.flatten.length)) ∧
      ((out.flatMap operands).map Prod.snd).Nodup := by
  have h := (operand_order steps).map Prod.snd
  rw [List.zipIdx_map_snd,dense_size,← List.range_eq_range'] at h
  exact ⟨h,h.nodup_iff.mpr List.nodup_range⟩


structure Store where
  wide : Nat → Word
  small : Nat → UInt8

namespace Layout

variable {p : Layout} {n : Nat}

def scatterAt (p : Layout) (route : Nat → Nat) (s : Store) (e : Operand) : Store :=
  let d := route e.2
  if d < p.cut then
    { s with wide := fun i => if i = d then e.1 else s.wide i }
  else if d ≠ skip then
    { s with small := fun i => if i = d - p.cut then low e.1 else s.small i }
  else s

abbrev scatter (p : Layout) := p.scatterAt p.destination

theorem cut_bound (h : p.Valid n) : p.cut < skip := by
  have c := h.capacity
  rw [picks,List.length_append] at c
  have := h.gates
  unfold cut skip
  omega

theorem skipped (h : p.Valid n) (s : Store) (e : Operand) (unused : e.2 ∉ p.picks) :
    p.scatter s e = s := by
  simp [scatter,scatterAt,destination,unused,Nat.not_lt.mpr (Nat.le_of_lt (cut_bound h))]

/-- Observe the disjoint wide and translated arrays at their flattened
    absolute destination. The small array itself starts at local index 0. -/
def observe (p : Layout) (s : Store) (i : Nat) : Word ⊕ UInt8 :=
  if i < p.cut then .inl (s.wide i) else .inr (s.small (i - p.cut))

def render (p : Layout) (x : Word) (i : Nat) : Word ⊕ UInt8 :=
  if i < p.cut then .inl x else .inr (low x)

theorem read_write (p : Layout) (s : Store) (e : Operand) (i : Nat) (live : i < skip) :
    p.observe (p.scatter s e) i =
      if i = p.destination e.2 then p.render e.1 i else p.observe s i := by
  simp only [observe,scatter,scatterAt,render]
  grind

private theorem fold_slot (p : Layout) (xs : List Operand) (s : Store)
    (i : Nat) (v : Word) (live : i < skip)
    (values : ∀ e ∈ xs, i = p.destination e.2 → e.1 = v)
    (hit : p.observe s i = p.render v i ∨ ∃ e ∈ xs, i = p.destination e.2) :
    p.observe (xs.foldl p.scatter s) i = p.render v i := by
  induction xs generalizing s with
  | nil => simpa using hit
  | cons a xs ih =>
    rw [List.foldl_cons]
    apply ih _ (fun e he => values e (List.mem_cons_of_mem _ he))
    rw [read_write _ _ _ _ live]
    split
    · rename_i same
      exact Or.inl (by rw [values a (by simp) same])
    · rename_i different
      rcases hit with old | ⟨e,he,eq⟩
      · exact Or.inl old
      rcases List.mem_cons.mp he with rfl | mem
      · exact (different eq).elim
      · exact Or.inr ⟨e,mem,eq⟩

def source (xs : List Word) (i : Nat) : Word := xs[i]?.getD (0,0,0)

/-- No property of the initial storage is needed. Every live entry is
    assigned, with all other incoming coordinates incapable of overwriting it. -/
theorem stored (h : p.Valid n) (xs : List Word) (len : xs.length = 2*n)
    (events : List Operand) (order : events.Perm xs.zipIdx)
    (s : Store) (x : Nat) (hx : x ∈ p.picks) :
    p.observe (events.foldl p.scatter s) (p.destination x) =
      p.render (source xs x) (p.destination x) := by
  have live := (destination_size h hx).2.1
  have valid := h.source x hx
  have present : xs[x]? = some (source xs x) := by
    simp [source,List.getElem?_eq_getElem (show x < xs.length by omega)]
  apply fold_slot _ _ _ _ _ live
  · intro e he addr
    have pos := distinct addr (Nat.ne_of_lt live)
    have same := List.mem_zipIdx_iff_getElem?.mp (order.mem_iff.mp he)
    rw [← pos,present] at same
    exact (Option.some.inj same).symm
  · exact Or.inr ⟨(source xs x,x), order.mem_iff.mpr
      (List.mk_mem_zipIdx_iff_getElem?.mpr present), rfl⟩


abbrev Output := List Word × List UInt8

/-- The two reference gathers, in the order of the flattened pick arrays. -/
def gather (p : Layout) (gs : List Gate) : Output :=
  let v := source (dense gs)
  ((pad p.wide).map v, (pad p.small).map (low ∘ v))

/-- Read the initialized prefix of each output. If it has odd length,
    copy that prefix's final coordinate into the unused second half. -/
def finish (p : Layout) (s : Store) : Output :=
  (pad ((List.range p.wide.length).map s.wide),
   pad ((List.range p.small.length).map s.small))

private theorem mapped (xs : List Nat) (f g : Nat → α)
    (h : ∀ i (hi : i < xs.length), f i = g xs[i]) :
    (List.range xs.length).map f = xs.map g := by
  apply List.ext_getElem (by simp)
  intro i hi _
  simpa using h i (by simpa using hi)

theorem same_arrays (h : p.Valid n) (gs : List Gate) (len : gs.length = n)
    (events : List Operand) (order : events.Perm (dense gs).zipIdx) (s : Store) :
    p.finish (events.foldl p.scatter s) = p.gather gs := by
  have sizes : (dense gs).length = 2*n := by rw [dense_size,len]
  have doneAt := stored h (dense gs) sizes events order s
  let result := events.foldl p.scatter s
  have wide : (List.range p.wide.length).map result.wide = p.wide.map (source (dense gs)) := by
    apply mapped
    intro i hi
    have m : p.wide[i] ∈ p.picks :=
      List.mem_append_left _ ((mem_pad _ _).mpr (List.getElem_mem hi))
    have x := doneAt _ m
    obtain ⟨eq,lt⟩ := wide_slot h i hi
    rw [eq,observe,render,ite_eq_left lt,ite_eq_left lt] at x
    exact Sum.inl.inj x
  have small : (List.range p.small.length).map result.small =
      p.small.map (low ∘ source (dense gs)) := by
    apply mapped
    intro i hi
    have m : p.small[i] ∈ p.picks :=
      List.mem_append_right _ ((mem_pad _ _).mpr (List.getElem_mem hi))
    have x := doneAt _ m
    have ge : ¬ p.cut + i < p.cut := by omega
    rw [small_slot h i hi,observe,render,ite_eq_right ge,ite_eq_right ge,
      Nat.add_sub_cancel_left] at x
    exact Sum.inr.inj x
  change p.finish result = _
  rw [finish,wide,small,pad_map,pad_map]
  rfl

def emit (p : Layout) (events : List Ticket) (s : Store) : Output :=
  p.finish ((events.flatMap operands).foldl (p.scatterAt p.wire) s)

/-- Complete ordered output, for arbitrary values, initial buffers and
    interleaving of independently numbered dots and singleton gates. -/
theorem emit_eq {gs : List (List Gate)} {out : List Ticket}
    (h : p.Valid gs.flatten.length) (steps : Interleave (queues 0 gs) out)
    (s : Store) :
    p.emit out s = p.gather gs.flatten := by
  rw [emit,wire_eq h]
  exact same_arrays h _ rfl _ (operand_order steps) s

end Layout
end Compact.Emission
