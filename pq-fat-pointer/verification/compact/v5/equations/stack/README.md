# Flat compression sumcheck prefix

Charon and Aeneas translate the production `read_sumcheck` controller.
The projection retains the sample order, scalar reads, constructor call
and early return at the first read or equation failure. It represents
the two error sources separately. The Lean adapters reuse the checked
reduction arithmetic and the typed events from the layer reader.

`RustStackIntro.agreement` relates the return and remaining events to
the independent compression prefix. `RustStackIntro.compression_begins`
factors that prefix out of the mathematical compression check. The
equivalence operates on typed transcript events. The transcript handoff
and the subsequent compression and packing callbacks are composed
separately.

Run `check.sh` with the pq-fat-pointer directory and a new output
directory. Put the stock arithmetic, reduction, layer and FlatProtocol
proof outputs on `LEAN_PATH`, and use the pinned extraction tools from
`verification/rust`.
