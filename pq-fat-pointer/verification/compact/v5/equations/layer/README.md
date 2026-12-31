# Native GKR layer folding

[The extraction](project.py) retains the Rust loop that reads two coefficients,
draws a challenge and updates the claim. It retains the exact three-limb
conversion from the native scalar to the primitives field type.

[The Lean proof](GkrLayer/LayerProof.lean) shows agreement with the independent
layer fold on every complete event stream. It preserves the chronological
challenge vector and the suffix. Separate theorems describe either coefficient
read failing and preserve the transcript state returned by that read.

The extraction uses a transcript interface modeled by typed events and
explicit failures. Connecting its callbacks to the full native second pass
remains a caller obligation. The arithmetic uses the checked portable F192
operations. The accelerated variants have separate correspondence proofs.

Run [check.sh](check.sh) with the stock Lean toolchain, checked RustField
and RustWide outputs and the FlatProtocol build on LEAN_PATH.

```sh
bash check.sh /absolute/path/to/pq-fat-pointer /new/layer-output
```

## Physical gate and word layer reader

`GkrTape` applies the same Charon translation as `GkrLayer` to the
physical v5 transcript. The generated Lean files differ only in namespace
and imports. `RustGkrTape.layer` works for every supplied length, start
claim and matching front event sequence. It proves the exact point order,
folded claim and remaining native tape. The layer length can be zero.

`RustGkrTape.prepared` splits the first-pass plan after the compression
sumcheck. It recovers all 14 gate rounds, three operands, four memory
challenges, two limbs, beta, eight word rounds and the 64 ordered slices.
The residual cursor starts at the exact packing schedule. The independent
equations separate the gate guard and the terminal linear check in
`RustGkrTape.Data.after_calls`. Their native control wiring remains a
separate proof.

Run `bash check_tape.sh PQ_ROOT NEW_DIRECTORY` with the pinned extraction
tools and the stock outputs of the layer, StackTape, and their dependencies
on `LEAN_PATH`. The script compares both generated translations, audits
the new declarations and requests a fresh official replay.
