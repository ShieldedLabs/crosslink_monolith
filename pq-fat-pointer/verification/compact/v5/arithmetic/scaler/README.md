# Plain versus table-based scalar multiplication

Run with the bundle output on LEAN_PATH. The only dependencies from the
bundle are RustField.Bound, RustField.Equations and their own imports.

```sh
bash check.sh /absolute/path/to/engine/upstream/crates/verifier/src /new/scratch/directory
```

The checker appends a single public wrapper to a scratch copy of the
hash-checked multilinear.rs. This reaches the private Scaler::new and
Scaler::mul methods without changing their bodies. The field constructors
and multipliers are opaque to this extraction. The external interface
calls the previously checked RustField multiplication and marks either
table operation as failed. Consequently successful execution proves
the table constructor and lookup are both unreachable on these inputs.

RustScaler.new_plain proves the actual below-256 dispatch for every
machine word. RustScaler.residual_correct and RustScaler.lane_correct
combine it with the rate-one model schedule. In standalone WHIR the
latter is only an extra bound, since word_weights is skipped.

The claims assume the provided uses count and the indicated level/size
conditions. They do not certify the outer loops that compute those counts,
arbitrary calls on larger tables or the excluded table operations.
