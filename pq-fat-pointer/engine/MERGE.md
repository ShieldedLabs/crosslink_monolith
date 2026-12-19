# Recursively merging complete fat pointers

Each signer set first produces a [flat proof](FLAT.md) of a separate
precommit. Given two to eight such proofs with the same WHIR stack log,
the merge operation produces one certificate for their ordered public
statements. Each statement contains its own vote, roster length, roster
commitment and bitmap. Validate each expected statement against consensus.
Quorum and distinctness apply within each vote. The caller decides which
votes, in which order, are required. Repeating a statement adds no stake.

This is one level of recursion. The parent proves the children’s WHIR
openings in leanVM. It carries public reductions that the final native
verifier checks again. That verifier needs no child proofs or signatures.
Certificate size and verifier work grow with the number of votes. The
merge command does not consume its own output.

## Reproduce the two-vote benchmark

Run in this directory. The saved flat proof covers height 10. Generate
the second proof at height 11 using the same deterministic test roster.
These fixture keys are public. Use separate output paths for each job.

```sh
./setup.sh
cargo build --locked --release
cargo test --locked --release
cargo run --release --manifest-path ../statement/Cargo.toml --example fixture -- 1024 /tmp/rec-full-11.batch /tmp/rec-full-11.public 11
exe=target/release/crosslink-engine
a=../lean/tests/vectors/packed-1024.public
b=/tmp/rec-full-11.public
"$exe" flat prove /tmp/rec-full-11.batch /tmp/rec-full-11.proof
"$exe" merge prove /tmp/parent.proof "$a" tests/vectors/flat-1024.proof "$b" /tmp/rec-full-11.proof
"$exe" merge verify /tmp/parent.proof "$a" "$b"
./bench-merge.sh "$a" tests/vectors/flat-1024.proof "$b" /tmp/rec-full-11.proof 5
```

For short iterations use two eight-signature fixtures with different
heights. The CLI takes alternating public and proof paths when proving
and just the public paths in the same order when verifying.

## CLWHIR02 measurements

For current small-fixture measurements, profile selection and the reusable
Rust API, see [RATES.md](RATES.md). The full-size results below use profile 1.

Five fresh processes on the i7-13700HX laptop (Linux KVM, 16 vCPUs,
8 GiB address-space limit) produced byte-identical 520,922-byte
certificates. Each covered two votes and 2,048 signatures. The
[raw log](../measurements/merge-2x1024-v2.txt) records each interval.

| Operation | Median |
| --- | ---: |
| Parent proving including input proof checks and witness preparation | 428.441 ms |
| Parent proving and self-check | 446.947 ms |
| Whole merge process including startup, compilation of the guest and I/O | 0.50 s |
| Independent verification with the guest initialized | 19.704 ms |
| Independent verification including setup and reading files | 73.026 ms |

The maximum prover RSS was 769,932 KiB. The parent VM executed 320,045
steps and produced 286,664 bytes of the certificate. These figures
exclude creating the two flat proofs and network transfers.

## What is bound

1. The [native reduction](src/flat/mod.rs) checks the roster, quorum,
   BLAKE3 arithmetic and wiring up to the WHIR boundary. The child proof
   supplies the remaining WHIR witness. The prover processes children in
   parallel and checks the input proofs before constructing the parent.
2. The [zkDSL guest](guest/merge.py) shares exponent tables and uses the
   opening verifier for the expected child profile. The compiler specializes the stack
   log and arity from the expected statements. For uniform committed widths
   it pins the zero lane count and compiles one row layout. The
   [grouped scheduler](guest/open_groups.py) processes level-zero queries
   in groups of 14 followed by individual tail rows. Mixed widths
   of the same log use the generic dispatch.
3. The guest resumes the overwrite sponge just after a squeeze. Its public
   digest binds, in order, each root, all nine retained sponge lanes,
   committed length in the exponent, sumcheck target, terminal basis value
   and full terminal point. Each scalar uses all three limbs. The guest
   checks the WHIR transcript, folding equations, Merkle openings and final
   check using the bound basis value.
4. The [final verifier](src/flat/recursion.rs) reconstructs each boundary
   from its expected statement and the exact public reduction bytes. It
   evaluates the basis at the supplied point, hashes these values using
   the same encoding and verifies one leanVM execution under this digest.
   A proof can refer back to the first roster, which is still checked
   against every expected commitment. Child WHIR proofs and paths are
   absent from the certificate.

New certificates start with `CLWHIR02`. The verifier also understands
`CLWHIR01` with the original paired guest and rate 1. Each statement has one roster
reuse flag, a little-endian u32 reduction length, the reduction bytes
(with roster omitted when reused) and 24 bytes per terminal coordinate.
The remaining bytes are the parent execution proof. The verifier derives
arity and dimensions from the supplied statements.

[Formal results and open obligations](../formal/SECURITY.md) cover the
split verifier predicate, binding and query scheduling. An end-to-end
security proof and independent audit remain open. There is no zero-knowledge
guarantee. The public data includes the roster and
intermediate signature digests.
