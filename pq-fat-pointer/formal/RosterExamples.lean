module

public import RosterConformance
public meta import RosterReference

/-! Synthetic byte strings for the admission prefix. All hints are opaque. -/

@[expose] public section
namespace RosterExamples
open RosterReference

private def header (n : Nat) (bitmap : List UInt8) : List UInt8 :=
  List.replicate 64 0 ++ [1] ++ List.replicate 10 0 ++
  [128, UInt8.ofNat n, UInt8.ofNat (n / 256)] ++ bitmap ++
  List.replicate (160 - bitmap.length) 0

private def row (id weight : Nat) : List UInt8 :=
  [UInt8.ofNat id, UInt8.ofNat (id / 256)] ++ List.replicate 46 (0 : UInt8) ++
  [UInt8.ofNat weight, UInt8.ofNat (weight >>> 8),
   UInt8.ofNat (weight >>> 16), UInt8.ofNat (weight >>> 24)]

private def hints (n : Nat) : List UInt8 := List.replicate (80 * n) 0xa5

/-- A kernel-checked witness that the byte-level admission relation is inhabited. -/
theorem admits_singleton : ∃ statement proof, RosterSpec.Admits statement proof 132 := by
  refine ⟨header 1 [1], row 0 1 ++ hints 1, (check_iff _ _ _).mp ?_⟩
  decide +kernel

-- Exactly two thirds, just above it, and a one-byte-short hint.
#guard check (header 2 [1]) (row 0 2 ++ row 1 1 ++ hints 1) == none
#guard check (header 2 [1]) (row 0 3 ++ row 1 1 ++ hints 1 ++ [42]) == some 184
#guard check (header 2 [1]) (row 0 3 ++ row 1 1 ++ (hints 1).take 79) == none

-- Duplicate key, zero stake, missing signer, extra bit, and malformed statement.
#guard check (header 2 [1]) (row 0 3 ++ row 0 1 ++ hints 1) == none
#guard check (header 2 [1]) (row 0 3 ++ row 1 0 ++ hints 1) == none
#guard check (header 1 [0]) (row 0 1) == none
#guard check (header 1 [3]) (row 0 1 ++ hints 2) == none
#guard check (header 1 [1] ++ [0]) (row 0 1 ++ hints 1) == none
#guard check ((header 1 [1]).set 64 0) (row 0 1 ++ hints 1) == none
#guard check ((header 1 [1]).set 75 127) (row 0 1 ++ hints 1) == none

-- One selected position in the second bitmap word.
#guard check (header 33 [0, 0, 0, 0, 1])
  ((List.range 32).flatMap (fun i => row i 1) ++ row 32 65 ++ hints 1) == some 1796

-- Full selections and maximum stakes on both sides of the word boundary and cap.
private def full (n : Nat) : Bool :=
  let bitmap := List.replicate (n / 8) 255 ++
    if n % 8 = 0 then [] else [UInt8.ofNat (2 ^ (n % 8) - 1)]
  let body := (List.range n).flatMap (fun i => row i 0xffffffff) ++ hints n
  check (header n bitmap) body == some (132 * n)

#guard [1, 31, 32, 33, 1023, 1024].all full

end RosterExamples
