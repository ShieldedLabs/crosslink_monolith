# V5 native WHIR query and configuration correspondence

The supported v5 range is rate one and a stacked size from 18 through 30.
The native table also contains sizes 16 and 17 and three other rates. The
proof makes no claim about those additional configurations. No Rust code or
protocol parameter changes are needed.

## Checked statements

* `ReaderWhirConfig.table` checks all 13 complete query rows in the extracted
  initializer against `FlatProtocol.queries` by kernel reduction.
* `ReaderWhirConfig.lookup` proves the lifted lookup returns that exact ordered
  slice, including repetitions and length. It accounts for both checked
  subtractions, each slice lookup, propagation of the option and the copy.
* `ReaderWhirConfig.ladder` proves termination and exact values of the two
  growing vectors. It includes the machine arithmetic, accesses to prior
  elements and pushes. `derive` proves the final length check succeeds.
* `ReaderWhirConfig.derive_signer` proves agreement with every corresponding
  level for any signer count from 1 through 1,024. Both vector lengths equal
  the table length. The count, number of folds and depth agree at each index.
* `ReaderWhirConfig.schedule_signer` passes the returned slice's own count
  and length to the extracted round helper. It proves exact agreement with
  the independent level, including 64 padded words at index zero and 48 later.

The signer-count theorems assume the supplied machine dimensions match
`FlatProtocol.shape`. The separate `ReaderGeometry.shape_exact` theorem
handles the native dimension calculation. [NativeSchedule.lean](NativeSchedule.lean) connects the translated geometry
and the exact rate-one slice to the extracted outer loop. The Lean proof
uses the same callback contracts as the phase model. The optimized native
callback code and the statements in the Rust wrapper that select these
components still need correspondence proofs.

## Reproduction from pq-fat-pointer

Use the repository's pinned Linux x86-64 Rust extraction tools and Lean 4.35
dependencies. Prepare the patched engine upstream with its normal setup
before running the commands. The extractor reads the three upstream source
files directly and rejects different full-file hashes.

```bash
set -euo pipefail
v=verification/compact/v5
scratch=$(mktemp -d)
python3 -B "$v/whir_config.py" "$scratch/first"
python3 -B "$v/whir_config.py" "$scratch/second"
for crate in rust_whir_table rust_whir_lookup rust_whir_config; do
    cmp "$scratch/first/$crate/$crate.llbc" "$scratch/second/$crate/$crate.llbc"
done
```

The default mode compares the generated models and evidence against the
checked-in versions. `--emit` writes a new candidate only to the requested
scratch directory. Review the source selection, generated output and changes
before accepting any new hashes.

The integrated stock kernel checks all nine modules and their consumers.
The two import-only files are required to be present and empty in the
declaration audit. Use a fresh directory.

```bash
bash "$v/kernel.sh" "$scratch/stock"
```

For a focused stock check, the following commands use an existing official v5
workspace that already contains the `ReaderLevel` prerequisites. They compile
all nine modules from source into a new directory. Point `stock` at the result
of the previous command or another stock workspace with the same pins.

```bash
stock="$scratch/stock"
dst="$scratch/focused"
mkdir -p "$dst/RustWhirLookup" "$dst/RustWhirConfig"
cp "$v/RustWhirLookup/"*.lean "$dst/RustWhirLookup/"
cp "$v/RustWhirConfig/"*.lean "$dst/RustWhirConfig/"
cp "$v/RustWhirTable.lean" "$v/ReaderWhirConfig.lean" "$dst"
(
    cd "$dst"
    unset LEAN_SRC_PATH LEAN_SYSROOT LEAN LEAN_CC LAKE LEAP_HOME
    export ELAN_TOOLCHAIN="$(cat "$stock/formal/lean-toolchain")"
    export LEAN_PATH="$dst:$(cat "$stock/formal/lean.path")"
    lean=$(elan which lean)
    for m in RustWhirTable RustWhirLookup/{Types,FunsExternal,Funs} \
             RustWhirConfig/{TypesExternal,Types,FunsExternal,Funs} ReaderWhirConfig; do
        "$lean" -j1 -o "$m.olean" "$m.lean"
    done
)
```

## Translation boundaries for human review

1. **Selection from the native crate.** `whir_config.py` checks and projects
   the full source of `lib.rs`, `layout.rs` and `whir.rs` in the patched verifier.
   It copies the selected lines byte for byte, preserving file and line
   positions. Removed lines become blank. The pinned regions retain the
   relevant imports, constants, error enum, length guard and both functions.
   Review must establish that removal of other items does not change name
   resolution or semantics. The compiled full engine remains outside this
   extraction.
2. **Static table argument.** The pinned Aeneas build stops at
   `InterpStatements.ml:616` for the compiler-promoted reference to the
   nested table at `whir.rs:52`. The table initializer and the configuration
   function are translated in separate passes from the original items.
   The lookup pass binds the table as an explicit shared static argument,
   leaving the lookup body byte-identical. The script checks this and the
   reversible signature change. `RustWhirConfig/FunsExternal.lean` supplies
   the separately extracted initializer at the call site. Human review must
   confirm that passing this shared table preserves the original read.
   The code observes no reference identity and performs no mutation.
3. **External definitions.** Charon includes the standard Option methods.
   `RustWhirLookup/FunsExternal.lean` gives `Option Never` its only possible
   discriminant and models a false compiler assumption as failure. The
   successful path does not need an unchecked premise. The derivation pass
   treats the lookup as external and links it to the preceding definitions.
   The generated `RustWhirLookup/Types.lean` and hand-written
   `RustWhirConfig/TypesExternal.lean` introduce zero definitions. The unused
   MaybeUninit template and all axiom templates are excluded from imports.
4. **Closed slice bindings.** The raw generated table has sixty nested
   closed let bindings. To keep elaboration tractable, the script gives each
   literal slice a top-level name in the same namespace. It checks the
   literal-only grammar, names, order, original contents and reversible
   transformation. The original output is retained in the scratch
   `rust_whir_table` directory. This normalization is part of the reviewed
   translation process.
5. **Tool and execution model.** The proof depends on the pinned Charon and
   Aeneas translations, library models and the ordinary compiler, target
   and runtime assumptions. Allocation is modeled through the Aeneas vectors.
   System allocation failure, OS termination, actual binary execution and
   the entire verifier are outside this theorem. The comparison against
   native Rust in `level_tests.rs` is separate empirical evidence.

`whir_config.json` records hashes of the source files, inputs, translator,
intermediate representations, raw Lean output, generated modules and reviewed
bridge files. The stock kernel checks the resulting Lean declarations. It
does not prove the correctness of Python source projection or the compiler.
