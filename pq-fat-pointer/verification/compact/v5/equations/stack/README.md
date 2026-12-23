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

## Physical transcript

`StackTape` uses the same Charon output as `Stack`. The Aeneas files differ
only in their namespaces and imports. The new adapters call the extracted
checked transcript and preserve transcript and round errors separately.
`RustStackTape.lockstep` proves the two translations pick the same
selector vector and take the same branch in each round. On rejection
the physical transcript has already sampled the rejecting round's
challenge. It leaves exactly the later rounds unread.

`RustStackTape.run` derives the selector length, number of rounds and
residual schedule from the preceding opening. Each scalar's representation
comes from the corresponding native read. The independent compression
checker rejects on a failed prefix. On success it continues with the same
point, claim and ordered events, preserving any WHIR suffix. This statement
assumes the successful structural pass and the proved opening state.
Later GKR equations, packing, links and basis construction remain separate.

Run `bash check_tape.sh PQ_ROOT NEW_DIRECTORY` with the pinned extraction
tools and the stock outputs of `check.sh`, its dependencies, and the
standalone v5 proof through `NativeInitialExit` on `LEAN_PATH`. The script
regenerates both translations, checks the exact generated files and their
normalized equality, audits all new declarations and requests a fresh
official Lean replay.
