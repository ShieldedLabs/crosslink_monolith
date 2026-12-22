module

public import Blake3Chunk

/-!
# The parameters of the Metal single-chunk shader

A closed family of programs with a fixed control-flow skeleton, not a
parser for arbitrary Metal. The printer and evaluator share the same
instructions, calls, table rows and constants. MetalSource checks the
printer against the production file. MetalCompression interprets the
array writes in order with unsigned 32-bit arithmetic.
-/

@[expose] public section
namespace MetalChain
open Blake3Chunk

inductive Register where
  | a | b | c | d

inductive Addend where
  | x | y | none

inductive Op where
  | add (dst src : Register) (arg : Addend)
  | rotate (dst src : Register) (shift : Nat)

structure Call where
  a : Fin 16
  b : Fin 16
  c : Fin 16
  d : Fin 16
  x : Fin 16
  y : Fin 16
  distinct : a ≠ b ∧ a ≠ c ∧ a ≠ d ∧ b ≠ c ∧ b ≠ d ∧ c ≠ d

def Call.index (k : Call) : Register → Fin 16
  | .a => k.a
  | .b => k.b
  | .c => k.c
  | .d => k.d

abbrev Row := Vector (Fin 16) 16

structure Program where
  initial : CV
  schedule : Vector Row 7
  start : Word
  stop : Word
  root : Word
  keyed : Word
  mix : List Op
  calls : List Call

def shader : Program where
  initial := #v[0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a,
                 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19]
  schedule := #v[
    #v[0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15],
    #v[2, 6, 3, 10, 7, 0, 4, 13, 1, 11, 12, 5, 9, 14, 15, 8],
    #v[3, 4, 10, 12, 13, 2, 7, 14, 6, 5, 9, 0, 11, 15, 8, 1],
    #v[10, 7, 12, 9, 14, 3, 13, 15, 4, 0, 11, 2, 5, 8, 1, 6],
    #v[12, 13, 9, 11, 15, 10, 14, 8, 7, 2, 5, 3, 0, 1, 6, 4],
    #v[9, 14, 11, 5, 8, 12, 15, 1, 13, 3, 0, 10, 2, 6, 4, 7],
    #v[11, 15, 5, 0, 1, 9, 8, 6, 14, 10, 2, 12, 3, 4, 7, 13]]
  start := 1
  stop := 2
  root := 8
  keyed := 16
  mix := [
    .add .a .b .x, .rotate .d .a 16, .add .c .d .none, .rotate .b .c 20,
    .add .a .b .y, .rotate .d .a 24, .add .c .d .none, .rotate .b .c 25]
  calls := [
    ⟨0, 4, 8, 12, 0, 1, by decide⟩,   ⟨1, 5, 9, 13, 2, 3, by decide⟩,
    ⟨2, 6, 10, 14, 4, 5, by decide⟩,  ⟨3, 7, 11, 15, 6, 7, by decide⟩,
    ⟨0, 5, 10, 15, 8, 9, by decide⟩,  ⟨1, 6, 11, 12, 10, 11, by decide⟩,
    ⟨2, 7, 8, 13, 12, 13, by decide⟩, ⟨3, 4, 9, 14, 14, 15, by decide⟩]

end MetalChain
