# One writer thread, or one logical authority

The `zebra-crosslink` crate is gone (#162), and the wallet and visualizer are their own program
(#520). FINALITY.md §§5.5 and 7.1 record where the crate's contents went. What is left is one
open question about the writer thread, and the rules for any change that settles it.

## Rules for every change

- Read the FINALITY.md sections a change touches before changing code. FINALITY.md labels each
  statement as **Book**, **Zebra Crosslink**, or **current tree**. Zebra Crosslink statements
  are requirements, Book statements are requirements wherever FINALITY.md does not record a
  Zebra Crosslink departure, and current-tree statements describe code that changes.
- Finality work lands in `zebra-state`, never in `zebrad::crosslink` (FINALITY.md §7.1).
- `σ` and the staking reward and payout code belong to other work. Nothing here changes
  `bc_confirmation_depth_sigma`, `pos_subsidy`, `update_bonds_with_pos_issuance`,
  `fixup_aggregated_stakes`, or the wallet reward projection.
- Databases written by an earlier derivation are deleted, not migrated. No code is added that
  loads them.
- A change to code FINALITY.md describes as current tree updates those FINALITY.md statements
  in the same commit (FINALITY.md §§5, 6, 8).
- Tests run through `phest.bat zebra-crosslink`, with a test-name filter as the fourth
  argument: `phest.bat zebra-crosslink Release Win64 <filter>`. Never call `cargo` directly.
  The node tests in `zebrad/tests/crosslink.rs` run headless (FINALITY.md §8.1).
  Each node test boots a zebrad in the test process and ends it with `process::exit`, so a
  test run is one process per test, and the harness's capture is turned off so the
  runner's per-instruction dump survives an abort:
  `$env:RUST_TEST_THREADS=1; $env:RUST_TEST_NOCAPTURE=1; .\phest.bat zebra-crosslink Release Win64 -p zebrad --test crosslink <test name>`.
  Both settings are environment variables because `phargo.bat` forwards `%4` through
  `%9` and splits `--test-threads=1` at the `=`, so a trailing `-- --nocapture
  --test-threads=1` never reaches the harness.
- After a change is committed, `zebra-crosslink/dilated_regtest/run.sh` runs against a Release
  build of the commit and must print `PASS` (DILATED_REGTEST.md). It is the system test the
  node tests are not: wallet, staking, BFT bootstrap and finality under 90x time dilation.
- A block loaded with `SHOULD_FAIL` costs the harness's full 30-second submission deadline:
  a rejected block never gets an answer from the ingest queue. The fork-rejection tests and
  diagram scene 3 therefore take minutes, not seconds.
- `REGTEST_BLOCK_BYTES` and `REGTEST_POS_BLOCK_BYTES` are written by the `#[ignore]`d
  `regen_test_data` in `zebrad/tests/crosslink.rs`; the diagram scenes by
  `crosslink_write_finality_diagram_scenes`. Both are regenerated, never hand-edited, whenever
  the block format or the header count of a BFT block changes.
- The build uses `panic = abort`: a new `assert!`, `unwrap`, or `expect` on a consensus path
  terminates the node when it fails.
- A gap between what a change asks for and what the test format can express is reported in the
  commit message and left as an `@Todo` beside the test. It never changes the test format.

## Open: one writer thread, or one logical authority

FINALITY.md §7.1 requires one authoritative state, coherent chain views, and serialized
consensus mutations. The tree meets that by running proposal, validation, decisions, bootstrap,
persistence and `fin` on the one `new_network::sync` thread. That couples BFT responsiveness and
liveness to PoW synchronization, and gives one loop several unrelated jobs.

The requirement is narrower than the implementation: related reads use one versioned snapshot,
and mutations that cross domains pass through one serialized authority. A dedicated BFT actor,
or atomic state-service operations, meets it without the shared thread.

To decide: whether FINALITY.md §7.1 states the requirement in that form. If it does, a change
that moves work off the sync loop is written against it rather than against the loop.
