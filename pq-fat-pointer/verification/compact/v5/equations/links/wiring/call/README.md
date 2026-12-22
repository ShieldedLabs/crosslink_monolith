# Generic Builder.call on the extracted sink

Run `check.sh PATH_TO_PQ_FAT_POINTER NEW_SCRATCH_DIRECTORY` with the Lookup
package and pinned tools. The projection copies the Builder declaration
and call body and exposes the four Wiring method signatures. Their unused
default implementations are omitted. The theorem specializes the resulting
generic Rust function to the four actual Eval methods, all of which override
any defaults.

RustCall.call_correct proves exact counter and flag placement, row advance,
the row-2 key exception, key injection, zero suffix, successful array
updates and the exact prepended rule order of FlatProtocol.Algebra.call.
It applies with any prior recorded history, any row below 561, byte
length ≤64, any 64-bit counter, and a key matching the four little-endian
words read from the supplied bytes. It leaves the higher-level signature,
path and quad loops and their key source as separate obligations.
