# CPU measurements

The target is a single recursive certificate for 1,024 distinct signatures
in five seconds, or **204.8 signatures per second** including aggregation.
This implementation misses it. Parallelizing over seats cannot eliminate the
time spent proving one seat or the dependent recursive merges.

These are local measurements on a Linux x86-64 VM reporting an Intel Core
i7-13700HX with 16 logical CPUs and 54 GiB available to the VM. Runs shared
CPU time with each other and some compilation. There was no GPU or remote
proving service. Peak resident memory is the Linux child-process high-water
mark. The test machine had more than 8 GiB installed. Fixture generation is excluded. The public statement
is 238 bytes, including a fixed 128-byte bitmap.

## Workload

| Operation | Result |
| --- | ---: |
| Native check of all 1,024 signatures, roster and quorum, including input read | 26.526 ms |
| RV32IM guest, seat 0 of a two-seat roster | 1,691,922 user cycles |
| RV32IM guest, first four seats of 1,024 | 6,732,752 user cycles |
| RV32IM guest, all 1,024 in one execution | 1,720,652,550 user cycles |

The last row took 38.018 s in the executor. The host checked the guest
journal against independent native execution of the same Rust predicate.
These rows measure checking and execution only. A complete proof for the
1,024-signature fixture was not generated.

The guest executes 573,440 BLINCS compression calls for 1,024 votes,
plus hashing for seat messages and commitments. At the measured cycle count,
the five-second target would require 344 million proved guest user cycles
per second across the workers before accounting for paging, segment padding
or recursive merges. This figure describes this RV32IM implementation only.
A specialized BLAKE3 proving circuit would have a different cost model.

## Recursive proof measurements

I built two independent one-seat proofs, recursively combined them and
verified the resulting certificate against the expected statement. The
[recorded receipt](tests/vectors/root.proof) is the output of the two-seat
run. The final serialized receipt includes a 222,668-byte STARK seal.

| Test | Wall time | Peak RSS | Receipt |
| --- | ---: | ---: | ---: |
| Two seats, sequential leaves and merge, segment exponent 20 | 836.012 s | 9.17 GiB | 223,774 B |
| One seat of 1,024, exponent 19, 8 threads, shared CPU | 749.961 s | 4.61 GiB | 223,814 B |
| Repeat merge of the two-seat proofs, exponent 19, isolated | 38.495 s | 1.42 GiB | 223,774 B |
| Validator, decode and verify, median of 15 runs | 10.368 ms | ≤ 14.1 MiB | 223,774 B |

The two-seat run used 16 Rayon threads per process, one job at a time.
The leaves took 385.609 and 386.634 seconds, with two segments each.
The merge took 63.556 seconds, with one segment and 33,521 user cycles.
The exponent-19 run overlapped the two-seat run and used four segments for one
signature. The two timings do not isolate the effect of segment size. The
smaller limit is the default because the larger run exceeded the memory budget.
Multiple processes on a single laptop can exceed that budget in aggregate.

The isolated merge includes process startup and file I/O. The validator
timer covers receipt decoding, checking the expected journal and verifying
the seal. It excludes file reads and decoding the public statement.
The 15 verification times ranged from 10.145 to 11.573 ms.

Even a single isolated merge exceeded the deadline. A binary tree of
1,024 one-seat proofs has ten dependent merge levels. Assigning one laptop
per leaf leaves that dependency intact. Both signature proving and proof
composition would need much faster backends.

## Reproduction

Run the build and two-seat instructions in [README.md](README.md). For the
two-seat timing with the larger segment size, set `PQ_SEGMENT_PO2=20`
explicitly on a machine with enough memory. For the larger fixture use the
following commands.

```sh
cargo run --release --locked --manifest-path statement/Cargo.toml --example fixture -- 1024 large.batch large.public
p=target/release/pq-fat-pointer
"$p" native large.batch
PQ_SEGMENT_PO2=20 "$p" execute large.batch 0 4
PQ_SEGMENT_PO2=20 "$p" execute large.batch 0 1024
PQ_SEGMENT_PO2=19 RAYON_NUM_THREADS=8 "$p" leaf large.batch 0 1 first.proof
```

The guest image used in this checkout was
`b66525b90e39eb5f537e0f3d48fc9c28e4921c461f986564c51650e1b895f303`.
