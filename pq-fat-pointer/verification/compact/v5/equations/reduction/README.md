# Native compression sumcheck

The [projection](project.py) retains the deployed constructor and round,
their weight loop and the two circuit constants. The Rust round evaluates
the quadratic with explicit arithmetic and the weight loop uses an
explicit counter. Pinned Charon and Aeneas check both bodies directly.

[Round](Reduction/Round.lean) relates the coefficient test, the error
decision and the accepted claim and challenge to the independent polynomial
model. [Weights](Reduction/Weights.lean) proves the initial zero and all
11,008 consecutive powers. The round theorem requires an available selector
entry and room for one challenge. The enclosing verifier is responsible
for establishing those conditions and supplying the authenticated transcript
values in order.

The [checker](check.sh) regenerates and compares the extraction. Run it
with the official Lean toolchain and the checked scalar and wide arithmetic
outputs on LEAN_PATH, together with the FlatProtocol build.

```sh
bash check.sh /absolute/path/to/pq-fat-pointer /new/sumcheck-output
```

The machine model invokes the checked portable F192 operations. Accelerated
F192 multiplication has [separate correspondence](../../arithmetic/README.md).
The transcript-to-equation adapter, later gates and final verifier composition
have separate obligations.
