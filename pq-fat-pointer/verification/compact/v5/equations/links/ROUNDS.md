# Physical link round reader and arithmetic

[The projection](project.py) takes `LinkRound`, `read_rounds`,
`reversed_point`, `fold_rounds` and `verify_dot` from the standalone
v5 links source. The first three functions retain their complete
bodies. The surrounding `verify_dot` entry changes visibility and
shortens the checked table path. The [prelude](prelude.rs) and
[typed signatures](ops.rs) isolate external operations.

[The physical read proof](LinksTape/Read.lean) applies on every
checked front segment with a matching round count. For each round the
reader obtains the first coefficient, the quadratic coefficient and
the subsequent challenge in order. The count may be zero and the
continuation is arbitrary. No later scalar is consumed.

[The point proof](LinksTape/Reverse.lean) gives the precise reversed
list of native challenges and the scalar interpretation. It includes
repeated challenges, the empty case and every vector bound.
[The fold proof](LinksTape/Fold.lean) uses the original chronological
order and any initial claim. [The composition theorem](LinksTape/Delayed.lean)
provides both results for the same vector. The caller can select the
initial claim after evaluating the reversed point, or reject earlier.

The RustNonce reader supplies the physical values. The field
operations use RustWide. The projected error code `2` denotes any
physical read error and `1` denotes an equation failure. The
successful first-pass trace premise excludes read failures in this
round theorem. This check ends at the interface to the evaluator and
the rest of the dot-product controller.

Put the checked stock outputs for Dot.Bridge, Eq.Weights and
GkrTape.Physical and their dependencies on `LEAN_PATH`. Then use the
pinned extraction tools and stock Lean from this directory.

```sh
bash check_rounds.sh /absolute/path/to/pq-fat-pointer /new/rounds-output
```

The script checks source pins, regenerates the Charon and Aeneas
projection, compares the generated Lean modules with their normalized
imports, checks local declarations and requests a fresh kernel replay.
