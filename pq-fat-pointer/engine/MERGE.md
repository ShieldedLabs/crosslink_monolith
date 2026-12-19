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

Run in this directory on Linux with Bash and GNU time. Generate both
votes using the same deterministic test roster. These keys are public.
The five timed flat trials at each height and ten parent trials verify
each output in a separate process. Use the first checked proof for
each height as the input to all ten merges.

```bash
(
set -euo pipefail
./setup.sh
(cd ../statement && cargo build --release --locked --example fixture)
(cd ../lean && cargo build --release --locked --bin crosslink-lean)
cargo build --locked --release --bin crosslink-engine
out=$(mktemp -d)
echo "Work directory $out"
ulimit -v 8388608
for h in 10 11; do
  f="$out/h$h"
  ../statement/target/release/examples/fixture 1024 "$f.batch" "$f.public" "$h"
  ../lean/target/release/crosslink-lean check "$f.batch"
done
for h in 10 11; do
  f="$out/h$h"
  mkdir "$f"
  TMPDIR="$f" ./bench-flat.sh "$f.batch" "$f.public" 5
  cp "$f"/*/flat.proof "$f.proof"
done
cmp "$out/h10.proof" tests/vectors/flat-1024.proof
TMPDIR="$out" ./bench-merge.sh "$out/h10.public" "$out/h10.proof" "$out/h11.public" "$out/h11.proof" 10
)
```

For short iterations use two eight-signature fixtures with different
heights. The CLI takes alternating public and proof paths when proving
and just the public paths in the same order when verifying.

## Reusing the guest across merges

Use `merge prove-many N` for a sequence of jobs with the same arity
(2–8), WHIR profile, stack log and lane specialization. Each job takes
one new output path and N public/proof pairs. For example, to prove both
orders of two existing votes and check the second certificate, run

```sh
bin=target/release/crosslink-engine
"$bin" merge prove-many 2 \
  /tmp/ab.parent /tmp/rec-10.public /tmp/rec-10.proof /tmp/rec-11.public /tmp/rec-11.proof \
  /tmp/ba.parent /tmp/rec-11.public /tmp/rec-11.proof /tmp/rec-10.public /tmp/rec-10.proof
"$bin" merge verify /tmp/ba.parent /tmp/rec-11.public /tmp/rec-10.public
```

The process compiles a `MergePlan` once. Every job checks its own
statements, recomputes the child reductions and verifies the new parent
before writing it. It refuses existing output paths and stops on the
first failure. Earlier completed jobs retain their outputs. A change of
shape needs a new invocation. The same API is available directly to
Rust callers through [MergePlan](src/flat/recursion.rs).

In [24 paired trials](../measurements/merge-resident-2x8.csv), the median
wall time per parent, including setup, I/O and process exit, fell from
**362.27 ms to 282.48 ms** when the four jobs shared a process. That is
22.0% less wall time. All 24 pairs improved. These were two eight-signature
votes, profile 1, precomputed flat proofs, on the 16-vCPU Linux laptop VM
under an 8 GiB address-space cap.

| Median per job | Fresh (96) | First in process (24) | Later in process (72) |
| --- | ---: | ---: | ---: |
| Read statements and prepare program | 43.04 ms | 42.39 ms | 0.014 ms |
| Prove including child checks | 297.15 ms | 299.38 ms | 242.58 ms |
| Prove and self-check | 309.18 ms | 311.91 ms | 254.97 ms |
| Independent verification after setup | 13.08 ms | 13.28 ms | 12.92 ms |

The two child orders produced certificates of 303,898 and 304,218
bytes respectively. All 192 certificates matched their corresponding
reference bytes and verified in fresh processes. Maximum resident-process
RSS was 769,404 KiB. In the CSV, `cold_ms`, `process_us`, `peak_kib` and
`minor_faults` describe a whole process, repeated on each of its jobs.
For wall time, sum `process_us / process_jobs` over the four rows per
pass and mode, divide by four, then take the median across passes.

```sh
./bench-merge-pairs.py --passes 24 --resident 4 \
  /tmp/rec-10.public /tmp/rec-10.proof /tmp/rec-11.public /tmp/rec-11.proof > /tmp/resident.csv
```

## Parallel first writes on Linux

In the [paired test of two eight-signature votes](../measurements/merge-pages-2x8.csv),
the [page initialization change](vm-pages.patch) reduced median parent
proving time by 14.5%. The engine writes one element near the start of
each 2 MiB region before separate workers fill stripes across the VM
witness and the bus product trees. This spreads page faults across
workers on Linux x86-64. The full column and tree fills still write
every value. The change has no effect on proof validity or serialization.

| Median of 36 fresh processes per build | Reference `86e4fa06` | Parallel first writes |
| --- | ---: | ---: |
| Parent proving including child checks | 342.48 ms | 292.80 ms |
| Proving through parent self-check | 353.37 ms | 305.96 ms |
| Process including setup, I/O and exit | 404.30 ms | 357.48 ms |
| Independent verification after setup | 12.70 ms | 12.79 ms |
| Prover peak RSS | 729.1 MiB | 729.0 MiB |
| Prover minor page faults | 6,481.5 | 5,314.5 |

The Linux KVM guest had 16 vCPUs and each process ran with an 8 GiB
address-space limit. Both builds used child profile 1 and the same
two precomputed proofs. The order alternated each pass. The new build
proved faster in 36 of 36 pairs. All 72 certificates were byte-identical
(303,898 bytes) and each passed verification in a separate process.
The largest peak RSS was 759,052 KiB. The two inputs here each have
eight signatures. The full-size run below includes this optimization.

To reproduce, save the reference executable separately, build the new
engine and use the small fixtures from the [rate sweep](RATES.md#reproduce-the-rate-sweep).
The paired benchmark uses GNU time.

```sh
for h in 10 11; do
  target/release/crosslink-engine flat prove /tmp/rec-$h.batch /tmp/rec-$h.proof
done
./bench-merge-pairs.py --passes 36 --reference /path/to/reference \
  /tmp/rec-10.public /tmp/rec-10.proof /tmp/rec-11.public /tmp/rec-11.proof > /tmp/pairs.csv
```

## CLWHIR02 measurements

For current small-fixture measurements, profile selection and the reusable
Rust API, see [RATES.md](RATES.md). The full-size results below use profile 1.

Ten fresh processes at `e6ab2dd0` on the i7-13700HX laptop (Linux KVM, 16 vCPUs,
8 GiB address-space limit) produced byte-identical 520,922-byte
certificates. Each covered two votes and 2,048 signatures. The
[raw log](../measurements/merge-2x1024-e6ab2dd0.txt) records each interval.

| Operation | Median |
| --- | ---: |
| Parent proving including input proof checks and witness preparation | 364.764 ms |
| Parent proving and self-check | 384.635 ms |
| Whole merge process including startup, compilation of the guest and I/O | 445 ms |
| Independent verification with the guest initialized | 23.367 ms |
| Independent verification including setup and reading files | 86.984 ms |

The maximum prover RSS was 750,812 KiB. The parent VM executed 320,045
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
