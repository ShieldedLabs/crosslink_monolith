# crosslink_zkp_epoch

One Epoch proof that a stake-weighted quorum of a four-seat roster signed, each with a real
BLINCS-128 signature. It is the aggregation step of `crosslink_zkp/PLAN.md` section 6, written
against the real prover in place of the toy in `crosslink_zkp`. A second circuit appends each
certificate to the certificate tree. Recursion did not fit Epoch as published; the section on it
says where it stopped.

## The statement

Public input: the roster commitment `rc`, the identity digest `T`, the bitmap, and the certificate
commitment `C`. The proof states that a roster of four (key, stake) seats hashing to `rc`, and
signatures, exist with:

- (a) the stake of the seats in the bitmap is a quorum: `3 * counted > 2 * total`;
- (b) every seat in the bitmap has stake and a BLINCS signature, valid under its roster key, over
  `m_j = BLAKE3 keyed by T of that key`; seats outside the bitmap count for nothing, and the bitmap
  names no seat past the roster;
- (c) `C = H(H(T || bitmap) || R)`, with `R` the Merkle root over the seats, a counted seat's leaf
  being the BLAKE3 hash of its 6,656 signature bytes and any other leaf zero.

Every hash is BLAKE3. Each commitment is `derive_key` under its own context string, listed at the
top of `src/lib.rs`. `T` is computed outside the circuit from namespace, value id, height and round.

The proof does not say that seats outside the bitmap stayed silent: a prover can leave a signer
out. A certificate stored without its signatures keeps `T`, the bitmap and `R`.

## The circuit

`lean/Quorum` holds the circuit, written in Epoch's Lean circuit language and exported by Epoch's
own compiler to `circuits/quorum.iwk` (30 MB, generated, untracked):

- `Unrank.lean`: the digits of a WOTS signature. BLINCS picks 64 base-5 digits of fixed counts
  from a 128-bit digest through a combinatorial number system. The prover supplies the digits and
  the chip ranks them back to the digest.
- `Seat.lean`: one seat. Roster leaf, message, and the BLINCS verification of `blincs_ref.py` call
  for call: 1,061 compressions. Then BLAKE3 of the signature bytes: 110 compressions.
- `Certificate.lean`: the four seats, both Merkle roots, the commitment and the stake comparison.

The circuit has 4,700 compression-sized frames and fills Epoch's fixed size of 2^21 words, which
holds 8,192 of them. Four seats use 58%, so one proof of this size holds six seats by count
(untried). A larger roster needs recursion or a larger Epoch size; Epoch's wire format is fixed to
this one.

`../pq-fat-pointer/blincs/reference/src/lib.rs` is the shared Rust port of the BLINCS-128
reference, checked byte for byte against its known-answer file (key, digits, three signatures).
`src/lib.rs` builds the statement and witness
and drives Epoch's prover and verifier.

## How Epoch is used

`Cargo.toml` depends on `ShieldedLabs/epoch-joinsplit` at revision `dc0f1961` through a path, a
checkout beside this repository, `../../epoch_measure/epoch-joinsplit`, with `epoch_local.patch`
applied. A path rather than a git dependency with a `[patch]`, because zebrad links this crate and
a dependency's own `[patch]` is ignored. `prepare.sh` makes that checkout and applies the patch. No
Epoch code is copied here. The patch has two parts:

- Carry-less multiplication through PCLMULQDQ on x86-64. Epoch at that revision has it only for
  ARM, and is about 100 times slower here without it (`crosslink_zkp/README.md`, `Epoch`). The
  CPU is asked at run time, as zebrad is built without `target-cpu`: each field operation in
  `src/field/gf128.rs` checks once and runs whole inside a function compiled for the feature, and
  the encoder's butterflies and the sumcheck's folds and pair sums run their loops inside one
  (`with_clmul`). Built with the feature (`target-cpu=native`), it is used inline everywhere.
- `src/composition/recovery.rs`: a public `compile_kernel`, since `compile` accepts only Epoch's own
  Recovery circuit. This crate pins its own circuit's BLAKE3 in `KERNEL_BLAKE3`.

A checkout that holds an earlier version of the patch needs `git checkout .` in it before
`prepare.sh` applies this one.

The Lean side takes Epoch as a Lake path dependency on the same checkout, and uses that checkout's
Lean packages. Epoch pins Rust 1.97.1 and Lean 4.36.0; `lean/lean-toolchain` pins the same Lean.
This crate and Epoch build unchanged on zebrad's Rust 1.94.0, which `rust-toolchain.toml` pins.

```sh
./prepare.sh                     # Once: the checkouts and the patch.
./export.sh                      # Lean to circuits/quorum.iwk and circuits/step.iwk.
./cargo.sh test --release        # BLINCS vectors, digits, the circuit against corrupted witnesses.
./cargo.sh test --release --test quorum -- --ignored --nocapture measure
```

`cargo.sh` runs cargo with `RUSTFLAGS` taken from `ZKP_RUSTFLAGS`, empty by default, as zebrad
builds it; `ZKP_RUSTFLAGS="-C target-cpu=native"` builds the compile-time path.

## Measured

One laptop (x86-64, 8 workers unless said), release build with `target-cpu=native`, four seats
all signing (taken before run-time detection; the next table compares the two):

| | |
|---|---|
| Proof | 80,204 to 81,068 bytes |
| Prove, 8 workers | 1.24 to 1.57 s |
| Prove, 4 workers | 1.64 to 1.84 s |
| Prove, 1 worker | 4.9 to 5.4 s |
| Verify | 41 to 63 ms (92 to 96 ms on 1 worker) |
| Private input | 27,232 bytes, built in under 1 ms |
| Signatures replaced | 4 x 6,656 = 26,624 bytes |

Epoch's own circuit of the same size took 1.8 s at 8 workers and 8.3 s at 1, so proving time
depends on the gate mix as well as the size.

PCLMULQDQ chosen at compile time against at run time, same laptop, same day, Rust 1.94.0, four
seats all signing, 4 or 2 runs each:

| Build | Prove, 8 workers | Prove, 1 worker | Verify, 8 workers |
|---|---|---|---|
| `target-cpu=native` | 1.29 to 1.58 s | 4.9 to 5.3 s | 58 to 64 ms |
| `target-feature=+pclmulqdq` only | 1.38 to 1.80 s | 6.2 to 6.4 s | 44 to 60 ms |
| Run time, a call for each carry-less product | 2.24 to 2.69 s | 11.7 to 11.9 s | 118 to 146 ms |
| Run time, as patched, release | 2.25 to 2.39 s | 8.2 to 9.7 s | 75 to 102 ms |
| Run time, as patched, as zebrad links it (no LTO, 256 units) | 2.46 to 3.07 s | 10.2 to 10.9 s | 78 to 91 ms |

As patched, run-time detection costs about 1.7 times the native proving time and 1.4 times its
verifying time. Most of the rest is in Epoch's outer phase (1.2 to 1.5 s against 0.75 s), whose
loops call field operations that are not inlined into a function compiled for the feature.

At four seats the proof is three times the signatures it replaces. Its size does not grow with the
seats inside it, so the saving starts at about 13 signatures a proof, which this circuit size
cannot hold. Aggregation alone does not pay at this size; the plan's recursion step is what would.

## The step circuit and the certificate tree

`lean/Quorum/Step.lean` is the quorum circuit plus the certificate tree of the plan's section 4 as
state. The tree is a Merkle tree of depth 32, written in order; its state is the count of leaves
and the root. The step's public input adds the count and root before and the root after, and the
circuit adds a fourth statement:

- (d) with `leaf = H(C || rc)`, some 32 siblings lead from a zero leaf at index `count` to the
  root before, and from `leaf` at the same index to the root after.

`CertificateTree`, `Step` and `verify_chain` in `src/lib.rs` are the Rust side. Measured: a step
proof is 80,908 to 80,972 bytes and takes 1.33 s at 8 workers, the same as the quorum alone (65
more compressions); a chain of 3 verifies in 168 ms.

A chain of steps is one proof a step, each verified, each root handed to the next: linear work
and storage, and at four seats three times the bytes of the signatures.

## Recursion: where it stopped and why

The step does not verify the step before it. A recursive step has to contain Epoch's verifier,
and that does not fit Epoch's one circuit size. Measured on proofs of the quorum circuit, with a
counting hash oracle and a timer put into Epoch's verifier for one run and taken out again:

| Epoch's verifier, one proof | |
|---|---|
| BLAKE3 compressions | 4,160 to 4,230 (3,104 to 3,176 chained, 1,058 extended) |
| Time, 8 workers | 46 to 54 ms |
| of which the linear terminal | 44 to 51 ms |
| Time, 1 worker | 81 to 85 ms, the linear terminal 79 to 83 |

Three things stand in the way, the first measured, the other two read from Epoch's code:

1. **Hashes.** A circuit of 2^21 words holds 8,192 compressions. The verifier's 4,200 are 51% of
   it and the step's 4,830 are 59%: 110% before any arithmetic. The plan's form, a step that
   verifies the previous proof and one aggregate proof, is 103% on hashes alone.
2. **Field arithmetic.** The verifier multiplies in GF(2^128). Over bits one multiplication is
   three 64 by 64 carry-less products, 12,288 gates or about three quarters of a compression. The
   parts of the verifier that do not grow with the circuit come to about 40,000 multiplications
   (terminal reconstruction, leaf and link checks, mask weights, one table of 8,192): about four
   circuits of this size.
3. **The linear terminal is not succinct.** The last check evaluates the circuit's own constraint
   matrices at the challenge point by walking every chip's gate program and all 42,000 ports. It
   is 95% of verifying time: millions of field operations, hundreds of circuits. No circuit of any
   size verifies it directly. It has to be deferred: each step would hand on a claim "the matrices
   evaluate to v at point r", claims would be merged two into one, and the last verifier would
   check one claim natively. That is a change to Epoch's protocol with its own soundness argument.

Epoch's size is also fixed: proof layout and parameters assume 2^21 words. With the third point
deferred, the first two need about 2^24 words, so about eight times the proving time (10 to 15 s
a step here) and a longer proof to verify in turn. That estimate is unbuilt, and it is the cost of
recursing on this code as it stands. Asked on 2026-12-19, an Epoch author guessed that a recursive
proof stays below 100 KiB at about 300 ms to merge two proofs into one, and said the best proof
size cannot be told in advance: a smaller proof costs more proving time and gives the next proof a
smaller verifier to prove. This laptop proves 7 to 9 times slower than an M4 (1.24 to 1.57 s here
against 172 ms there for a circuit of this size), so about 2 to 3 s a merge here.

The Epoch authors say they merge two proofs in half a second on an M4 Pro
(`EPOCH_PRESENTATION.txt`, lines 333 and 454) and call recursion over bits "more nasty" but not
impossible (line 668). None of that is in their public repositories. The shortest way on is their
merge code; the second is to design the deferred claim above with them.

## Theorems

`lean/Quorum/Theorems.lean` states and proves, with no `sorry`, no axiom beyond Lean's standard
three (`propext`, `Classical.choice`, `Quot.sound`) and no `native_decide` or `bv_decide`:

- The digit encoding: the rank of increasing positions is injective, bounded and onto
  (`rank_injective`, `rank_lt`, `rank_surjective`); the four digest slices fit (`slices_fit`); the
  chip's `choose` is the binomial (`choose_eq_binom`).
- `thermometer_digit`: four ordered bits are a digit, and bit `k` says the digit is at least `k`.
- `quorum_sound`, `quorum_complete`: the 68-bit equation the circuit states holds exactly when
  `3 * counted > 2 * total` over the natural numbers.
- The tree: `path_root_set`, `path_root_binding`, `append_sound`, the last being statement (d)
  for a hash without collisions.

They are about the mathematics. Epoch's framework gives a circuit program no semantics in Lean, so
nothing here ties them to the compiled chips. `choose_eq_binom` and `slices_fit` evaluate the
chip's own `choose` in the kernel (`decide +kernel`) for Pascal's rule over the range the chip
uses. `lake build Quorum` checks them in about 25 seconds, without Mathlib.

## Tests

`tests/quorum.rs` draws a fresh seed each run and prints it; `QUORUM_SEED=<hex>` replays one.

- An honest random roster and quorum satisfies the constraints, proves and verifies.
- The proof is refused for any other roster commitment, identity, commitment or bitmap, and after
  any altered byte.
- Any single flipped bit of the private input is refused, except in the signature bytes of a seat
  outside the bitmap: the statement says nothing of them, and its last 1,248 are free.
- (a) A bitmap without a quorum; a stake the roster does not hold; exactly two thirds; stakes at
  the top of 64 bits.
- (b) A counted seat with random bytes for a signature, with no stake, with a signature over
  another identity, with another seat's signature; a bitmap bit past the roster.
- (c) A signature byte altered in each of its eight regions, with hints and commitment recomputed
  and without; a second valid signature by the same key in place of the committed one.
- The prover, run on a forged seat, yields no proof.
- (d) Three steps chain from the empty tree and verify; a chain out of order, without its start,
  or with another step's proof is refused. An altered sibling, a wrong count (also past 32 bits),
  another root before or after, a reserved word in use, a leaf that is not the certificate's, a
  write over an earlier leaf, and a step without a quorum are each refused.

Refusals are checked on the constraint system directly (`check_satisfies`), which is exact, and
the last case through the prover.

## Not done

- The Lean theorems do not reach the compiled chips: the circuits' meaning rests on these tests.
- Epoch's soundness is taken as given, and so is the patch's `compile_kernel`, which skips no
  check other than the digest pin.
- The roster is four seats with no rotation, and `T` is not tied to a chain.
