# Accelerated verifier scalar multiplication

Run after the portable scalar check with its output on LEAN_PATH.
The pinned Rust toolchain needs the rust-src component and its vendored
library dependencies. The script builds offline Apple standard library
metadata for cross-extraction on x86_64 Linux.

```sh
bash check.sh /absolute/path/to/engine /new/scratch/directory
```

The wrapper includes unmodified, hash-checked copies of the verifier field
and host-clmul sources. It exposes the latter as an internal module using
a crate alias. The hardware profiles select x86_64 with PCLMULQDQ, and
aarch64-apple-darwin with target-cpu=apple-m1. Generated Types and Funs
must match the checked files byte for byte in both profiles.

RustHost.mul_correct and RustApple.mul_correct establish successful execution
and agreement with FlatProtocol.Algebra.mul on all pairs of three-word
inputs. The proofs include the calls through the host wrapper, the
instruction operands and immediate selection, and the return path through
field reduction. External intrinsic definitions specify the lane and bit
semantics, including the little-endian 128-bit transmute, and model each
64-bit carry-less product as XOR convolution. Trust in those semantics,
the Rust-to-Lean translation, and the actual compiler and CPU remains.
The distinct F192 vector and lookup-table paths are outside these two
theorems.
