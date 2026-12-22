# V5 native transcript callback correspondence

This check projects the actual Rust bodies in the patched verifier's
`transcript.rs` at their original line numbers. The projection adds no
production code. It leaves the nonce search and protocol parameters untouched.

## What to review

* `ReaderNonce.GrindExit` specifies the consumed and remaining bytes, scalar
  log, error, buffer and one-use cache. `grind_exact` establishes it for all
  machine bit counts and both values of `checked`. Zero bits return immediately.
  A truncated read consumes only whole eight-byte words. A complete read
  records the scalar before testing its upper two limbs. A nonzero upper
  limb rejects even on unchecked replay and before tag 4 is absorbed.
* A narrow nonce uses tag 4, then one squeeze. The fourth little-endian
  word supplies the checked low-bit predicate and enters the cached challenge.
  The mask covers the entire word for 64 or more bits. The cached challenge
  remains set even when the checked mask fails. Replay skips only that mask.
  `mixed_exact` relates the four decoded words to `TapeBuffer.mix` for all
  byte strings. `sample_cached` consumes the cache with no squeeze and
  `sample_fresh` uses exactly one squeeze.
* `checked17_reference`, `sample_reference` and `value_reference` connect
  the three projected native methods to the independent Lean walks via
  `PhysicalChecks.nonce`, `PhysicalTape.sample` and `PhysicalTape.value`.
  Normal scalar observations use tag 1. The independent walks discard state
  on rejection. Separate operational theorems retain the returned native
  state for review.
* The `_window` lemmas handle a single unread slice containing both cursor
  regions. The front must hold 24 bytes or the back region must be empty.
  This includes every truncation in the front-only case. Sampling needs no
  front budget. The independent cursor stores the back region reversed.
  `resume` recovers the next window invariant and the ordered event history
  for any successful operation.

Humans should review the exact extracted source selection and external
models alongside the Lean statements in [the declaration audit](WideAudit.lean). This check does
not approve a protocol profile, establish the security of grinding or
prove the complete controller calls the methods in the required order.

## Preconditions and translation boundaries

1. `nonce.py` checks the complete SHA-256 of six source files. It keeps
   selected line ranges byte for byte, inserts blank lines for other items,
   adds imports for the isolated crate and supplies a non-executable
   `Step::output` placeholder behind the opaque hash interface. Review
   must confirm the projected imports, data declarations and removed
   unrelated items preserve the resolution and meaning of each selected
   body. The placeholder must never be linked. The compiler target, Charon
   and Aeneas are pinned by the repository's Rust extraction profile.
2. The Aeneas discriminant macro uses the same top-level Lean instance
   name for the verifier error enum here and in the WHIR projection.
   The projector renames the local `VerifierError` token to
   `TranscriptVerifierError` in the two generated files. It checks that
   reversing this renaming recovers both files byte for byte and records
   the hashes before and after renaming. The Rust enum and all of its
   constructors retain the original order and payloads. The two `*External.lean` files are hand-written. The emitted
   axiom templates are hashed but never imported. The generic template for
   `Option::unwrap_or_else` omits the mutable capture returned by the
   translated closure. The scoped `FnOnce` interface retains that state and
   passes through the original state if the cache was populated. The mask
   closure has no captures. Review the models of those two option methods
   and `u64::checked_shl` against the pinned standard library.
3. `compact::tape_scalar` calls the existing extracted `RustRoster.tape_scalar`.
   The hash transcript is represented by its sole `TapeBuffer` field.
   Its wrapper uses `TapeBufferReader.encode` for the three little-endian
   words and tag, `RustRoster.tape_absorb` and `RustRoster.tape_squeeze`
   with the existing portable XOF, and decodes the low 32-byte output as
   four little-endian words. Review the wrapper and mapping to the production
   `proof_hash` crate. Native BLAKE3 and accelerated kernels still need
   independent correspondence checks. The real `E` declaration and constructor
   are projected. No field multiplication is used here.
4. The caller establishes a valid represented buffer, an empty cache before
   observations and enough space to append one scalar. System allocations
   must succeed. The zero-bit lemma and cached-sample lemma need no such
   premises. The physical event list is ghost state. The main verifier still
   must establish the window budget, initial state and dataflow through the
   callbacks. The reference nonce walk is tied to checked 17-bit verification.
   Unchecked replay has its own exit theorem and confers no acceptance.

## Reproduce from `pq-fat-pointer`

Use the repository's prepared patched engine upstream, pinned Linux x86-64
Rust extraction tools and Lean 4.35 dependencies. Both runs below check
the generated Lean and metadata against the retained files. For an explicit
new review, `--emit` writes only to the requested new directory.

```bash
set -euo pipefail
v=verification/compact/v5
scratch=$(mktemp -d)
python3 -B "$v/nonce.py" "$scratch/first"
python3 -B "$v/nonce.py" "$scratch/second"
cmp "$scratch/first/projection/rust_nonce.llbc" "$scratch/second/projection/rust_nonce.llbc"
```

Use the v5 kernel script after registering the ten modules in the workspace.
For a focused check independent of Leap, use a stock v5 build containing
`PhysicalChecks`, `TapeBufferReader` and `TapeSchedule`. Its `lean.path` must
contain only official Lean dependencies. All ten local modules are rebuilt
from their Lean sources below and the transitive closure is checked by
`leanchecker --fresh`.

```bash
bash "$v/kernel.sh" "$scratch/stock"
stock="$scratch/stock/formal"
dst="$scratch/focused"
mkdir -p "$dst/RustNonce"
cp "$v/RustNonce/"*.lean "$dst/RustNonce/"
cp "$v"/ReaderNonce*.lean "$dst/"
(
    cd "$dst"
    unset LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
    export ELAN_TOOLCHAIN="$(cat "$stock/lean-toolchain")"
    export LEAN_PATH="$dst:$(cat "$stock/lean.path")"
    [[ $LEAN_PATH != *"/.lake/leap/"* ]]
    bin=$(dirname "$(elan which lean)")
    for m in RustNonce/{TypesExternal,Types,FunsExternal,Funs} \
             ReaderNonceMix ReaderNonceMask ReaderNonceSteps ReaderNonceGrind \
             ReaderNonce ReaderNonceWindow; do
        "$bin/lean" -j1 -o "$m.olean" "$m.lean"
    done
    LEAN_NUM_THREADS=1 "$bin/leanchecker" --fresh -v ReaderNonceWindow
)
```
