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
