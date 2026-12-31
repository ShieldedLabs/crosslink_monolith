# NEON fixed-image BLAKE3 assembly check

Run from `pq-fat-pointer/engine/sme` with Python 3.10+ and Rust 1.94
with its Apple AArch64 target installed. The script reads the expanded
assembly for the isolated NEON module. It uses the independent BLAKE3
G and message permutation from `check_stream.py`.

```sh
tmp=$(mktemp -d)
for chip in apple-m1 apple-m4
do
  rustc +1.94.0 --edition 2024 --target aarch64-apple-darwin \
    --crate-type lib -O -Ctarget-cpu="$chip" --emit asm \
    src/neon.rs -o "$tmp/$chip.s"
done
python3 verify/check_neon.py "$tmp/apple-m1.s" "$tmp/apple-m4.s"
```

The model follows all 64 labeled message words from the four input
rows through TRN and ZIP and the two saved scratch vectors. It reads
the byte permutation for ROR8 from the emitted constant. For XAR and
SLI it checks every basis bit of a pair of 32-bit lanes. These
instructions only select bits of the XOR, so this covers arbitrary
inputs. In particular, the high bits of the 64-bit rotate that came
from the adjacent lane must be overwritten by the original lane's bits.

The resulting lane operations are compared against seven BLAKE3 rounds
using symbolic expression trees modulo associativity and commutativity
of wrapping addition. The script checks the eight final XORs and the
store order of all four digests. Nine deliberately altered instruction
sequences must fail. The check is sensitive to the Apple assembler dialect,
instruction ordering, emitted constant format and loop structure.

The script assumes valid row widths, inputs and output ranges, correctly
supplied chaining words, IV, flags, offsets, loop counters and scratch
buffer. It assumes the modeled instruction semantics, compiler and assembler.
It does not establish Rust memory safety, ABI preservation, feature support,
dispatch logic, fallback, hardware execution or proof-system security.

Use the differential tests on Apple hardware as well. Confirm
`backend=neon-xar` appears on a SHA3-capable CPU. An unsupported CPU
checks only the zero-length fallback.

```sh
CROSSLINK_SME_TRACE=1 cargo test --manifest-path ../proof-hash/Cargo.toml \
    --test neon --test standard -- --nocapture
```
