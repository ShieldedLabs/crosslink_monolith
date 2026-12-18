# crosslink_zkp_epoch

One Epoch proof that a stake-weighted quorum of a four-seat roster signed, each with a real
BLINCS-128 signature. It is the aggregation step of `crosslink_zkp/PLAN.md` section 6, written
against the real prover in place of the toy in `crosslink_zkp`.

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

`src/blincs.rs` is a Rust port of the BLINCS-128 reference, checked byte for byte against its
known-answer file (key, digits, three signatures). `src/lib.rs` builds the statement and witness
and drives Epoch's prover and verifier.

## How Epoch is used

`Cargo.toml` depends on `ShieldedLabs/epoch-joinsplit` by git revision `dc0f1961`, and a `[patch]`
section points that dependency at a checkout beside this repository,
`../../epoch_measure/epoch-joinsplit`, with `epoch_local.patch` applied. `prepare.sh` makes that
checkout and applies the patch. No Epoch code is copied here. The patch has two parts:

- `src/field/gf128.rs`: carry-less multiplication through PCLMULQDQ on x86-64. Epoch at that
  revision has it only for ARM, and is about 100 times slower here without it
  (`crosslink_zkp/README.md`, `Epoch`).
- `src/composition/recovery.rs`: a public `compile_kernel`, since `compile` accepts only Epoch's own
  Recovery circuit. This crate pins its own circuit's BLAKE3 in `KERNEL_BLAKE3`.

The Lean side takes Epoch as a Lake path dependency on the same checkout, and uses that checkout's
Lean packages. Epoch pins Rust 1.97.1 and Lean 4.36.0; so do `rust-toolchain.toml` and
`lean/lean-toolchain`.

```sh
./prepare.sh                     # Once: the checkouts and the patch.
./export.sh                      # Lean to circuits/quorum.iwk.
./cargo.sh test --release        # BLINCS vectors, digits, the circuit against corrupted witnesses.
./cargo.sh test --release --test quorum -- --ignored --nocapture measure
```

`cargo.sh` runs cargo with `RUSTFLAGS` unset, so that the `target-cpu=native` of
`.cargo/config.toml` holds: the PCLMULQDQ path is chosen at compile time.

## Measured

One laptop (x86-64, 8 workers unless said), release build, four seats all signing:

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

At four seats the proof is three times the signatures it replaces. Its size does not grow with the
seats inside it, so the saving starts at about 13 signatures a proof, which this circuit size
cannot hold. Aggregation alone does not pay at this size; the plan's recursion step is what would.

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

Refusals are checked on the constraint system directly (`check_satisfies`), which is exact, and
the last case through the prover.

## Not done

- Nothing here is proven in Lean: the circuit's meaning rests on these tests.
- Epoch's soundness is taken as given, and so is the patch's `compile_kernel`, which skips no
  check other than the digest pin.
- The roster is four seats with no rotation, and `T` is not tied to a chain.
