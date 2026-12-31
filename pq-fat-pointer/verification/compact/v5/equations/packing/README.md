# Packed BLAKE3 coefficients

The [projection](project.py) retains the indexed Rust coefficient builder.
[The loop theorem](Packing/Loops.lean) proves the order and exact padded
length for the supplied equality-weight arrays. It relates each populated
entry to the independent coefficients given the pointwise weight laws.
[The padding theorem](Packing/PackWeights.lean) shows that the zero suffix
leaves multilinear evaluation unchanged.

Run [check.sh](check.sh) with the stock Lean toolchain, the checked RustField
and RustWide directories and the FlatProtocol build on LEAN_PATH.

```sh
bash check.sh /absolute/path/to/pq-fat-pointer /new/packing-output
```

The caller's layout and equality-weight computation, transcript handling and
final packing equality are separate obligations.
