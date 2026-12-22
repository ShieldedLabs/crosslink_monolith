module
import all TapeDigest
public import MerkleShape

/-! A leaf has a padded hash image and a potentially shorter row on the
    wire. Restore the response for every original occurrence in order. -/
@[expose] public section
namespace Compact.Portable.MerkleFrontier
open FlatSpec FlatProtocol

set_option maxHeartbeats 900000

def unpack : Nat → Bytes → List Nat
  | 0, _ => []
  | n+1, xs => low 8 xs :: unpack n (xs.drop 8)

def encodeWords (words : List Nat) : Bytes :=
  words.flatMap (littleEndian 8)

theorem unpack_exact (n : Nat) (xs : Bytes) (size : xs.length = 8*n) :
    encodeWords (unpack n xs) = xs := by
  induction n generalizing xs with
  | zero =>
    have e : xs = [] := List.eq_nil_of_length_eq_zero (by omega)
    simp [unpack, encodeWords, e]
  | succ n ih =>
    unfold encodeWords at *
    rw [unpack, List.flatMap_cons, TapeDigest.word_roundtrip xs (by omega),
      ih (xs.drop 8) (by rw [List.length_drop]; omega), List.take_append_drop]

theorem zero_prefix (n : Nat) :
    encodeWords (List.replicate n 0) = List.replicate (8*n) 0 := by
  induction n with
  | zero => rfl
  | succ n ih =>
    unfold encodeWords at *
    rw [List.replicate_succ, List.flatMap_cons, ih,
      show littleEndian 8 0 = List.replicate 8 0 by rfl,
      show 8*(n+1) = 8+8*n by omega, List.replicate_add]

def padded (wide : Bool) (words : Nat) (row : Bytes) : Bytes :=
  if wide then List.replicate (8*(64-words)) 0 ++ row else row

def leafWords (words width : Nat) (row : Bytes) : List Nat :=
  List.replicate (width - words) 0 ++ unpack words row

/-- For a full-width or unpadded row the left padding is empty. The
    word count law is the same one required by the native subtraction. -/
theorem padded_exact (words width : Nat) (wide : Bool) (row : Bytes)
    (size : row.length = 8*words) (padding : width = if wide then 64 else words)
    (fits : words ≤ width) :
    (leafWords words width row).length = width ∧
    encodeWords (leafWords words width row) = padded wide words row := by
  have count (k : Nat) (xs : Bytes) : (unpack k xs).length = k := by
    induction k generalizing xs with
    | zero => rfl
    | succ k ih => simp [unpack, ih]
  constructor
  · rw [leafWords, List.length_append, List.length_replicate, count]
    omega
  · rw [leafWords, show ∀ a b, encodeWords (a ++ b) = encodeWords a ++ encodeWords b
        from fun _ _ => List.flatMap_append, zero_prefix, unpack_exact words row size]
    cases wide <;> simp [padding, padded]

/-- Any returned table element is determined by its position. -/
theorem lookup_eq_of_mem {table : List Node} {q : Nat} {row : Bytes}
    (unique : (indices table).Nodup) (mem : (q,row) ∈ table) :
    table.lookup q = some row := by
  induction table with
  | nil => contradiction
  | cons x xs ih =>
    rcases x with ⟨i,a⟩
    have h : i ∉ indices xs ∧ (indices xs).Nodup := List.nodup_cons.mp unique
    rcases List.mem_cons.mp mem with eq | member
    · cases eq
      simp
    · have ne : q ≠ i := by
        intro e
        apply h.1
        rw [← e]
        exact List.mem_map.mpr ⟨(q,row),member,rfl⟩
      simp [List.lookup_cons, show (q == i) = false by simpa using ne, ih h.2 member]

theorem present {table : List Node} {q : Nat} (mem : q ∈ indices table) :
    ∃ row, (q,row) ∈ table := by
  obtain ⟨⟨i,row⟩,h,e⟩ := List.mem_map.mp mem
  exact ⟨row,by simpa only [← e] using h⟩

def pick (table : List Node) (q : Nat) : Bytes := (table.lookup q).getD []

theorem chosen {table : List Node} {q : Nat}
    (strict : Sorted table) (mem : q ∈ indices table) :
    (q, pick table q) ∈ table := by
  obtain ⟨row,h⟩ := present mem
  have nd : (indices table).Nodup := ((sorted_iff table).mp strict).imp
    (fun lt => ne_of_lt lt)
  simpa [pick, lookup_eq_of_mem nd h] using h

/-- A binary-search result only has to point at a matching table entry.
    The reversed association list used by openRows returns that very
    row for every occurrence, including each repeated query. -/
theorem restore (table : List Node) (qs : List Nat) (find : Nat → Bytes)
    (keys : indices table = positions qs)
    (hit : ∀ i ∈ qs, (i,find i) ∈ table) :
    qs.mapM (fun i => table.reverse.lookup i) = some (qs.map find) := by
  have strict : (indices table).Pairwise (· < ·) := keys.symm ▸ positions_strict qs
  have nd : (indices table).Nodup := strict.imp (fun lt => ne_of_lt lt)
  have rev : (indices table.reverse).Nodup := by
    simp [indices, List.map_reverse, show (table.map Prod.fst).Nodup from nd]
  clear keys strict nd
  induction qs with
  | nil => simp
  | cons q qs ih =>
    have eq := lookup_eq_of_mem rev (List.mem_reverse.mpr (hit q (by simp)))
    simp [List.mapM_cons, eq, ih (fun i hi => hit i (List.mem_cons_of_mem q hi))]

theorem restore_pick (table : List Node) (qs : List Nat)
    (keys : indices table = positions qs) :
    qs.mapM (fun i => table.reverse.lookup i) = some (qs.map (pick table)) := by
  apply restore table qs _ keys
  intro q hq
  apply chosen
  · rw [sorted_iff, keys]
    exact positions_strict qs
  · rw [keys, mem_positions]
    exact hq

end Compact.Portable.MerkleFrontier
