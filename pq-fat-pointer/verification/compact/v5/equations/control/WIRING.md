# Binding the checked equality tables to the GKR controller

[The adapter](GkrWiring/Adapter.lean) gives both callbacks of
`RustGkrControl.Linear` concrete semantics. It calls the translated
`RustEqChecked.eq_table_checked` on the gate, memory and word points
of lengths 14, 4 and 8, respectively. The remaining weight premise
comes directly from the accepted compression sumcheck.

* [The bounded transpose proof](GkrWiring/Bounds.lean) shows that
  the reverse schedule reads only indices below 11,008, including the
  256 output gates.
* [The weight proof](GkrWiring/Powers.lean) recovers consecutive
  powers of rho from the actual reduction vector. It proves agreement
  of the finite zip with all inputs used by the reverse schedule.
* [The storage proof](GkrWiring/Storage.lean) covers the 1,152 memory
  entries and the resize from 11,904 to 16,384 entries. It checks
  the 4,480 zero entries and the 16-entry equality table used by
  the nine pairs of limbs.
* [The evaluation proof](GkrWiring/Terminal.lean) covers all 256 chunks
  of 64 coefficients and the matching point weights. It uses
  `FlatTranspose.exact_check` and the matching bias proof from
  `FlatTranspose.Forward`.

[The composition theorem](GkrWiring/Run.lean) specializes the projected
controller to `Algebra.tables`. It assumes an accepted sumcheck,
the first-pass plan and the correct active weight. No external
linear-evaluation or powers assumption is needed at that boundary.

The tape, checked equality table calls and outer control use the
translated definitions. The finite weight generation, transpose,
memory updates and dot products use source-level mathematical models.
Their fidelity to the native iterator and intrinsic implementations
remains a separate obligation. This is a functional correspondence
result for flat v5, conditional on the documented source and machine
assumptions.

## Replay

Run the stock checks for GkrControl, Eq and FlatTranspose first.
Put their checked outputs on `LEAN_PATH`, then run the following.

```sh
bash check_wiring.sh /absolute/path/to/pq-fat-pointer /new/wiring-output
```
