# Flat GKR wiring and carry transpose

Use the compiled RustField.EqTable + FlatProtocol import path and run

    bash check.sh /path/to/pq-fat-pointer /new/output

This package has two separate checks.

1. The source projection preserves the Rust rounds, forward wires, reverse
   pass, reduction weights and wiring bodies verbatim. The script pins
   these fragments by hash. The harness runs the non-XOF path with a
   symbolic F192. Distinct inputs have distinct variables. Rust addition
   and multiplication intern ordered expression trees by structural
   equality, with no simplifications. The harness compares all 33,024
   forward expressions, 11,904 transposed coefficients and the constant
   for independent gate weights, then all 16,384 padded coefficients and
   the constant after the GKR and memory weights. It regenerates the
   560-instruction trace using the original rounds function. The trace
   must match the Lean input byte for byte. Equality-table values are
   variables indexed by coordinate and arity.
2. The kernel-checked model uses actual represented three-word field
   values and a scoped CommSemiring instance built entirely from proved
   machine arithmetic. The finite tape is checked for topological order,
   336 ascending carry indices and in-range state outputs. FlatTranspose
   proves the following facts, with arbitrary values, including invalid
   witnesses.

   * dot_scatter accounts for every scatter update, including predecessor
     carries, collisions and zero carry-in, and reduces masked rotations
     to modulo 32.
   * dot_reverse proves the reverse algorithm computes the dual of the
     forward execution for every bounded tape. native_transpose includes
     the digest seeds, IV selection, 372-word truncation and zero padding.
   * wiring_correct adds the 18 memory limbs, check_correct handles the
     final 256-by-64 sliced dot product and bias_correct the constant.
   * gate_scalar, memory_scalar and start_scalar respectively relate the
     single weighted gate, full memory evaluation and five-term initial
     claim to FlatProtocol.Algebra operations. The 2 used in limb
     packing is the field element with low limb 2.

Boundary: the symbolic source projection is a differential check, outside
the Lean kernel. The reference Rust loop and FlatTranspose model are
separate implementations. Neither the Rust iterator/allocator behavior
nor equivalence of FlatTranspose.forward to the full imperative
FlatProtocol.Algebra.circuit evaluator is established in this package.
The gate and forward packages establish the latter equivalence in Lean.
FlatTranspose.gateMap denotes this tape model. This package covers only
verify_outputs(false). Transcript parsing, hardware realization and
cryptographic soundness are distinct obligations.
The GKR projection pins the producer's call site in gkr_prover.rs and
runs its unmodified wiring wrapper. The symbolic stub checks two serial
calls on the exact gate and memory coordinates. It does not execute
the whole producer or prove its iterator implementation.
