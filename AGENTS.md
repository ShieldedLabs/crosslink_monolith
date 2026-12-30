# Repository Agent Instructions

## Crosslink book subtree

`crosslink_book/` is a bidirectional, squashed Git subtree of the
`crosslink_book-upstream` remote's `main` branch. The expected remote is:

```text
crosslink_book-upstream https://github.com/ShieldedLabs/crosslink_book.git
```

Git remotes are clone-local configuration. If the expected remote is missing,
create it before using the tools:

```text
git remote add crosslink_book-upstream https://github.com/ShieldedLabs/crosslink_book.git
```

The repository-root `subtree` script is adapted from
`ShieldedLabs/zcash-dev-suite` and is the shared primitive for subtree
operations. Invoke it through Bash:

```text
bash subtree <add|ls|pull|diff|push|rm> [arguments]
```

For routine two-way synchronization, use one of the repository-root scripts:

```text
bash sync-crosslink-book.sh [commit message]
sync-crosslink-book.bat ["commit message"]
```

The scripts perform the required sequence:

1. Synchronize `main` with `origin/main` using merge semantics.
2. Commit uncommitted changes beneath `crosslink_book/` only.
3. Pull `crosslink_book-upstream/main` into the subtree with `--squash`.
4. Push the extracted subtree history to `crosslink_book-upstream/main`.
5. Push the resulting monolith history to `origin/main`.

The subtree mirrors `main`. Push `main` with the sync script, never a bare
`git push`, so that every push carries the book both ways and neither copy
drifts from the other. The two drifted apart from September to December 2026
while the script still synced `dev`.

Subtree pushes intentionally do not use `--rejoin` or create rejoin checkpoint
commits. A rejoin makes the extracted book commit a parent of a monolith
commit, which makes the entire `crosslink_book` history reachable from the
monolith branch. Native subtree pushes may rescan monolith history; that cost is
intentional to keep the repositories' commit histories disconnected.

Do not replace this sequence with an ordinary topology-flattening rebase while
subtree merge commits are local-only. If the monolith remote advances after a
subtree operation, merge it with `git pull --no-rebase`.

The synchronization scripts refuse staged changes outside `crosslink_book/`,
and leave unstaged ones alone, so they run while others have work in progress.

For individual operations, the canonical commands are:

```text
bash subtree pull crosslink_book main
bash subtree push crosslink_book main
```

## ZIPs

`crosslink_book/src/zips/` specifies the Crosslink protocol as drafts for the
zcash/zips repository; `crosslink_book/src/zips.md` says which draft covers
what. The protocol is whatever a second, independent implementation would have
to match to agree with this one: consensus rules, block, transaction and
message formats, parameters, fork choice, staking, rewards, the network
protocol, and the RPC and light-client behaviour wallets rely on. Refactors,
speed, storage, the GUI, tests and tooling are not the protocol.

A commit that changes the protocol, on `main` or `dev`, fixes the ZIP text it
makes false, in the same commit, as part of the work, without asking anyone
whether to. Most changes need a few lines or none.

The same holds for the book's design prose, and for both the test is whether
an existing sentence became false. A change that contradicts no sentence
needs no edit: add no sentence, clause or aside to record it. If the only
edit you can think of is an addition, make none.

- The ZIP text is a rough first draft. None of it is settled: whoever writes a
  part properly may replace that part's text wholesale, and its sections may be
  split, merged or moved to another ZIP or a new one.
- The ZIPs and this book stand on their own: nothing in them relies on the TFL
  Book or Crosslink 2, and nothing describes Crosslink as a modification of it.
  What they need from it is stated here, as Crosslink's own design, and
  Crosslink's security argument is written in this book. The one mention is a
  single sentence of credit in the Trailing Finality ZIP.
- A ZIP specifies only what Shielded Labs designed for Crosslink. What Zcash
  or Zebra already does (the reorganization limit, fees, block hashing,
  relay) is cited where Crosslink depends on it, never specified. Read the
  code to learn the design, not to copy this version of Zebra: constants and
  quirks that hang on it get a `TODO`, not a value.
- A ZIP states as a rule only what the code does or what a protocol designer
  decided. A fix proposed in an issue, a review or an audit stays a proposal
  until a designer adopts it, however settled it reads, and a designer who
  points you at an issue adopts only the part they named. Write the rest as a
  `TODO` naming the issue. The report of a ZIP edit lists each rule it states
  that the code does not yet do, and who decided it.
- Leave `TODO` lines alone: each waits for a full write-up by the part's
  designer. For a protocol part that no section covers, add only a heading and
  a `TODO` line naming the code, in the right ZIP.
- Replace what became false; don't append. State the protocol as it is: no
  history or provenance, no "now" or "no longer", no "X, not Y" where Y is a
  former design, no denial of something nobody wrote. Rationale argues for
  the design as it is; it names an alternative only where a reader would
  otherwise propose it, never a design Crosslink once had.
- A ZIP never cites the code, outside `TODO` lines. A ZIP that needs the code
  to be understood has failed.
- Bring each paragraph you touch, and only those, into the form that
  `crosslink_book/src/editing/zips.md` sets out; read it before your first ZIP
  edit in a session.
- Use the terms in `crosslink_book/src/glossary.md`. A term's code name
  appears only in its entry there. A new term gets an entry.

## Commit titles

A commit that fixes a GitHub issue, even partly, ends its title with `(#N)`:
`Wallet: Resend transactions a reorg drops (#47)`. Never put a closing keyword
(`Fix`, `Fixes`, `Close`, `Resolves`, or their other forms) before `#N`; GitHub
would close the issue on reaching `main`, before anyone reviews it.

A commit that finishes an issue's work also moves the issue's ZenHub card to
Review/QA, where the issue stays open until someone reviews it. A commit that
only makes progress names the issue the same way and leaves the card where it
is. ZenHub's GraphQL API (`moveIssue`) moves a card; without a ZenHub API key,
say in your report which cards need moving.

A semicolon in a title joins two unrelated changes only. Two parts of one fix
join with "and".

## Chain directory names

`ZebradConfig::load_with_env` in `zebra-crosslink/zebrad/src/config.rs` appends
the chain's directory name, such as `crosslink_nightly_20261102`, to the state
cache directory. To start a new chain, change only the date in that name, to
the day the chain launches to its users, as well as either `nightly` or
`featurenet`. Never append anything else to it: no suffix naming a parameter,
a feature or a reason.

Changing the name starts a new chain, and the old chain's state stays behind
under the old name.

## Regtest configs

Regtest follows upstream Zebra's rule: a config that names no upgrade heights
gets every upgrade through Canopy at block 1 and nothing after it. A config for
a Crosslink Regtest must therefore name two things:

- `NU8 = 1` under `[network.testnet_parameters.activation_heights]`, which
  starts NU5 through NU8 at block 1.
- Crosslink's height: `bootstrap_activation_height` under
  `[network.testnet_parameters.crosslink]`, or, without that table,
  `Crosslink = 150` beside `NU8`. The height must be the one BFT bootstraps from.

A missing line gives no error. The node starts and mines, but without NU8 the
upgrades from NU5 wait for Crosslink's height, and without either line the chain
stops at Canopy's rules and Crosslink never activates. Copy both tables from
`zebra-crosslink/dilated_regtest/node0.toml.in`. A Rust test that calls
`Network::new_regtest` sets `nu8` and `crosslink` in its
`ConfiguredActivationHeights` for the same reason.

## Known test failures

A failure listed here, with the error its entry gives, is not rechecked,
investigated or reported. A failure that is not listed here is new. Whoever
fixes one of these deletes its entry in the same commit, and whoever settles
that a new failure is no regression adds one. A test that can never pass here is
marked `#[ignore = "<reason>"]` in the code and has no entry.

These always fail. Do nothing about them:

- `a_lock_on_a_value_every_host_withholds_still_decides_the_height` (tenderlink,
  `lock_stall`): "deadlocked". The engine has a real stall that is still open,
  and the test passes once it is fixed.
- `a_valid_value_every_host_withholds_without_a_lock_still_decides_the_height`
  (tenderlink, `lock_stall`): "deadlocked". The engine has a second real stall
  that is still open, and the test passes once it is fixed.
- `push_history_tree_chain`, `forked_equals_pushed_history_tree` and
  `finalized_equals_pushed_history_tree` (zebra-state): "owes a staking share".
  Upstream's generated chains hold no stake, and Crosslink's rewards need some.
- `fdldf_block_info_layout` (zebra-state): the two byte lists differ. It expects
  eight value pools, and Crosslink's record adds three staking pools.
- `block_read_stops_at_height_boundary` (zebra-state): usually "a block read must
  not advance into the next height" (2 against 5), sometimes "Operation timed
  out", when RocksDB does not settle within the test's ten seconds on the Windows
  laptop.
- `getblocktemplate_long_poll_returns_submit_old_false_on_new_tip` (zebrad,
  `zebrad-tests`): "the startup template must settle".
- `getrawtransaction_confirmations_include_non_finalized_blocks` (zebrad,
  `zebrad-tests`): "legacy block with TFC citation".

These fail on a busy machine or beside other tests. Run the test alone once, and
report it only if it fails alone:

- `real_ingest_boots_and_survives_valid_corpus` and
  `empty_tx_block_must_be_rejected` (zebrad): "Ingest::boot called twice in one
  process". Each needs its own process, so the second one to run always fails.
- `peers_with_full_listings_coming_and_going_do_not_stall_sync_or_grow_the_relay`,
  `sixty_four_peers_listing_full_statuses_fill_the_wanted_set_without_stalling_sync`,
  `a_peer_listing_every_wanted_id_can_leave_without_stalling_sync` and
  `many_overdue_asks_are_re_made_and_given_up_on_without_stalling_sync`
  (zebra-state): a call takes longer than its 50 ms bound.
- `slow_whole_block_completes_in_its_original_slot` (zebra-state): "Control ping
  took" over a second "behind the Bulk backlog".
- `v4_with_sapling_spends` and
  `the_halo2_cache_is_reused_only_for_the_transaction_that_earned_it`
  (zebra-consensus): a shared verifier task was cancelled.
- `compact_serving_deadline_starts_after_successful_delivery` (zebra-network):
  "timeout while waiting for a request".
- `blocks_without_a_compact_announcement_fall_back_to_block_inventory`
  (zebra-network): "Elapsed".
- `download_cap_holds_a_requester_over_loopback` (tenderlink).

These scenes (zebrad, `crosslink`) are slow. Give each the time limit named here,
and any other scene 400 seconds:

- `crosslink_bft_conflicting_quorum_is_still_known_after_a_restart`: 155 to 260
  seconds alone and over 300 beside others. Allow 600.
- `fuzz::crosslink_fuzz_engine_inputs_offer_children_naming_the_parents_tfc_with_other_bytes`:
  1,900 seconds. Allow 3,000.
- `fuzz::crosslink_fuzz_generator_checks`: 3,500 seconds. Allow 6,000. Its
  minimum counts are set for its default 200 seeds, so a smaller
  `CROSSLINK_FUZZ_SEEDS` range fails with "too few inputs".

## Units

cTAZ means Crosslink TAZ, the featurenet's coin: 1 cTAZ is 100,000,000 zats.
The "c" is never centi-, so 10 cTAZ is 1,000,000,000 zats.

## GUI work

Any change to the GUI (`crosslink-wallet/`: its screens, layout, drawing, input or
speed) is built, run and checked through `crosslink-wallet/gui.sh`. It builds the GUI
alone in about 20 seconds, runs it on mock data with no window, and answers in
text and small images. Never build zebrad to look at a GUI change, and never
write a new script to drive or screenshot the GUI. `crosslink-wallet/GUI_DEV.md` is
the manual: read it before the first GUI change of a session.

Whoever adds a GUI feature is its designer, even when the request says only to
implement it. Read `crosslink-wallet/GUI_DESIGN.md` first and decide what the person
sees first, what their hand does, and what form each control's job calls for.
The screens as they stand are not the standard to copy. A new button in a new
row is the first idea and seldom the best: ask whether something already on
screen can do the job, and what the change pushes out of place. Add a
typeface, an icon, an image, an animation or a new kind of control when the
design calls for one, and write it into that file's vocabulary.

The report of a GUI change has a part headed `Design`: for each new thing on
screen, the form and place you chose, one you turned down, and why; then the
one image a person should look at.

```text
bash crosslink-wallet/gui.sh run 'shot before'  Before the first edit: look at the screen as it is.
                                                With no uncommitted GUI change, any gui.sh command
                                                also records every screen, to compare with later.
bash crosslink-wallet/gui.sh check              After each edit: build, run every script and random
                                                input, say what changed on screen.
bash crosslink-wallet/gui.sh run '<commands>'   Try one thing, e.g. 'click "Send"; shot send; lint send'
```

- A GUI change is done only when `check` ends in `check: ok` and you have read
  every image it names and every line of it that says `new`. It names one
  image for each way the screens changed, not one for each screenshot. Say in
  your report which changes you meant to cause.
- Look at the result yourself: read the PNG that `shot`, `lint` or `diff`
  names. Do not report a visual change you have not seen.
- Judge a design with `squint` (what the eye lands on first), `targets` (what
  can be pressed, how big, how it answers the pointer) and `style` (the sizes
  and colours in use).
- Check what moves (an animation, a scroll, a delay) with `settle`, `film` and
  `track`; speed with `gui.sh bench`; a real window's frame timing with
  `gui.sh pace`.
- Design the GUI for a 1920x1080 display at scale 1 and 60 Hz, and keep it whole on a
  1280x720 display at scale 1. The windows those leave room for are what the tools call
  `mainline` (1920x1000, where every scripted run starts) and `minspec` (1280x640). `check`
  runs every screen at both. Choose text sizes at scale 1.
- The interface zooms from 0.55 to 1.6 with Ctrl+minus and Ctrl+equal, on top of the
  display's scale, and every screen has to stay whole at each pair. Size everything in the
  interface with `ui.scale`, and draw it in the layout, never in the block map's pass.
  `check` holds the main screen to this with `scales` and `pinned`; run `scales` on a screen,
  pane or dialog you add or change, and say in the report which scales you looked at.
- Check how a screen takes a change of size with `resize` (the window) and
  `drag` (a pane's divider). Each moves a step at a time, as a hand does, and
  says from what size text is cut off or overlaps, what jumps, and what
  follows a frame late. `check` does this for the main screen; run both on a
  screen or a pane you add or change.
- A screen at rest is not the whole of it. Much of this GUI opens, expands or
  switches when pressed ("Finalizer Filters", "Network Info", a row of the
  history, each dialog), and what opens pushes the rest of the page about.
  `explore` presses everything on a screen and whatever each press brings up,
  and says for each what it opened, what that moved, which faults it brought
  and what undoes it. `check` does this for the main screen at both sizes:
  read the image of each state your change touches, and the one with all of
  them open at once. Run `explore` yourself inside a dialog or a pane you add
  or change.
- A new screen or behaviour gets lines in a script under `crosslink-wallet/scripts/`,
  so `check` covers it from then on.
- A crash or a hang prints the script line it happened on. A random-input
  crash leaves `target/gui/now/monkey/monkey.gui`, which replays it.
- The mock data is in `crosslink-wallet/src/bin/gui-mock.rs`. If the screen you need cannot
  be reached from it, add to the mock data; do not start a node.
- Use no worktree for GUI work. `check` compares with the last commit's screens,
  which `gui.sh` records by itself under `base`: never record `base` yourself
  after editing. `gui.sh snap <label>` keeps any other state to compare with.
- `gui.sh` takes 5 to 40 seconds. Start it in the background when you have
  reading to do meanwhile.
- The scripted run has no real window. What only a real window shows (the
  pointer's shape on screen, the title bar, the clipboard, how it feels) is
  unchecked unless a person looked: say so.
