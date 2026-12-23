# Algebra connecting the extracted kernels

Use the checked module output directories from each package.
This command assembles a fresh import tree, checks the additional modules,
audits all their declarations and replays the kernel.

```sh
bash check.sh new-directory scalar-out wide-out host-out neon-out ymm-out xmm-out mixed-out
```

RustField.Assoc and RustField.Unit prove associativity and distributivity of
the represented field operations, identities and versions for all natural
numbers below 2¹⁹². The proof uses linearity of the base multiplication
loop and the fact it commutes with one multiplication by X.

RustField.EqTable proves the arithmetic of an arbitrary number of LSB-first
doublings. ScalarBridge.weights_correct identifies every resulting entry
with FlatProtocol.Algebra.eq. RustField.EqPacked connects the actual
four-way multiplication kernels on Apple and x86 to a four-parent update.
The remaining scalar tail uses reversed operands and has the same result.

RustField.Bound proves that the rate-one FlatProtocol level schedule stays
below the 256-use cutoff of verifier/src/multilinear.rs for terminal
multilinear evaluation and for the optional lane weight kernel. This is a
bound on the model schedule, not a source-level control-flow proof.

RustMixed.Merge proves arithmetic agreement for arbitrary lists folded
from six zero words by pairwise XOR of flattened coefficients. The output
is reduced by the extracted x86 or Apple reduction. The as_flattened_mut
iterator, heap and slice manipulation, MaybeUninit reads and writes, and
the enclosing verification code remain outside these results.
