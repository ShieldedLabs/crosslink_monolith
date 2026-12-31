# Receive's post-drive RX-PC timeout: narrower checked obligation

## Result

**The candidate redundancy argument is now proved for an explicit unbounded
metadata transition relation and checked against composed, unchanged Rust
control-flow slices on finite metadata domains. It is not a machine-checked
Rust refinement proof. No reachable extra timeout, agreement violation, or
operational witness was established.**

This narrows `CORRESPONDENCE.md` blocker 2 and `EVIDENCE_AUDIT.md` section 5.3;
it does not retroactively change either report or any original model/result.
Baseline: `39f89cc44ae6bcaca2d05494b57896acbc89bd1d`. No production source,
original checker, model, README, package file, or original checksum manifest
was edited. All activity was offline, above transport; no network, node,
real key, signature bytes, database, or encoded packet was used.

## 1. What the Lean proof actually establishes

`rx_timeout.lean` proves the following, for arbitrary signer/value types,
arbitrary finite input lists (including repetitions/conflicts), arbitrary
initial rows and rounds, and arbitrary quorum predicate `Q`:

1. One eligible current-PC merge never removes occupancy. It leaves its
   signer's column occupied provided a protected OWN column was already
   occupied. Replacement permission can be arbitrary; same-frame quorum
   support is not an additional occupancy premise.
2. Iterating the merge preserves every previously occupied column and covers
   every eligible input signer. `mergeAll_covers` derives this from the OWN
   premise; it does not assume final RX coverage.
3. Starting from this merged row, the invariant is **RX current-round coverage
   OR (positive current round AND unexpired timer 3)**. It is preserved by
   arbitrary finite sequences of the defined metadata microsteps:
   - same-round occupancy growth with unchanged timer 3;
   - arming timer 3 to `base + inc * round`, with `inc > 0`;
   - strictly increasing round entry, clearing rows and disabling timer 3;
   - round-zero height entry, preserving rows and disabling timer 3.
4. If a nonterminal `drive` exit has its actual bottom guard disabled,
   `not (expired3 AND Q(retained-PC))`, the RX-union guard is also disabled.
   In the covered case the union is exactly the same signer predicate; in the
   fresh-timer case expiration is impossible. No quorum intersection,
   cryptography, agreement, or final-redundancy assumption is used.

`merged_call_union_disabled` combines the batch merge and trace theorem: the
only RX-to-input premise is that every accepted PC at the merge round occurs
in the eligible input list. RX at every later round may be arbitrary.
The successful check's printed axiom dependencies contain only Lean's ordinary
`propext`, `Classical.choice`, and `Quot.sound`; no `sorryAx` or new axiom.
These are proofs about the written relation, not a certified extraction of
Rust semantics. The relation deliberately has **no elapsed-time operation**.

## 2. Source connection, and exact remaining premises

Paths below are under `tenderlink/`; source/slice hashes are printed by the
checker and pinned in `results/rx-timeout-pins.sha256`.

| Proof duty | Source evidence / boundary |
|---|---|
| Eligible PC list is exactly the accepted current-PC subsequence | `src/engine/core.rs:281–307` scans every indexed position, ignores rejected/noncurrent/Enter records, and indexes by authenticated signer. `index_timeout:141–154` uses the same accepted current-PC criterion. PV iterations do not write PC. Admission/cryptographic provenance itself is not reproved here. |
| Protected own-PC column is occupied | `src/engine.rs:1189–1202` inserts the materialized OWN; `insert_own:1163–1172` uses the local column. Recovery clears then materializes/reinserts current OWN before returning (`core.rs:1015–1042`). `boot` refuses an existing descriptor (`engine.rs:904–911`). This is a **reachable API/storage-state premise**, not a property of every syntactically accepted descriptor. |
| Retained-PC weight equals occupied signer-set weight | Current PC rows must be typed, current and signer-aligned: `row_weight` sums the *stored vote's signer* (`engine.rs:1151–1161`), but `timeout_weight` sums occupied *column indices* (`core.rs:155–164`). The full row invariant is still required; arbitrary misaligned arrays are not covered. |
| No same-round PC erasure between merge and return | Merge only inserts/replaces (`core.rs:280–307`); materialization inserts own (`engine.rs:1163–1202`). Ordinary `start` clears rows (`:1446–1447`) only at a higher round in this call; height `start(0)` preserves them (`:1448–1450`). Proposal install/resolution and certificate staging do not write volatile PC rows (`core.rs:455–515`, `engine.rs:1371–1407`). |
| Every row-clearing start is strictly increasing | `drive:733–743` uses checked `round+1`; premerge jump selects a greater round (`core.rs:407–451`) and therefore lies before the chosen merge cut. `drive:618–623` uses the special row-preserving height start at zero. Round overflow is an error, not a successful continuation. |
| Newly armed positive-round PC timer is positive | `start` disables all timers (`engine.rs:1434–1440`); `arm` sets timer from checked `Timeouts::at` (`core.rs:553–565`), whose multiply/add fail on overflow (`engine.rs:60–68`). Config enforces `inc_precommit > inc_prevote > 0` (`:124–130`). Base zero and round zero are intentionally allowed and handled by coverage instead. |
| Successful nonterminal drive exit disables retained-PC timeout | Top/early exits are Decided or still PreRound (`core.rs:582–624`); every other successful normal return passes the row-only expiration/quorum branch (`:730–745`). Branch errors propagate via `?`, so receive never reaches its later selector on that failure. |
| No elapsed time or hidden row mutation inside the call | Timer subtraction is in elapsed-time API loops (`core.rs:835–844,877–888`), not receive/drive. Nested self-supply recurses into drive (`engine.rs:1498–1538`); successful proposal completion changes slot/status/intents, not PC occupancy/timer countdown (`:1540–1603`). Storage and sinks must obey their specified synchronous semantics, not externally mutate the engine/config/descriptor while borrowed. |

**Unclosed machine-checked connection:** prove that *every* successful Rust
receive/drive execution, including nested proposal supply and storage callbacks,
projects to this relation, with the listed reachable OWN/row and stable-storage
premises. The table supplies a source-level argument and the finite checks
exercise it; neither is a verified Rust semantics or full source induction.
This is much smaller than assuming the final RX continuation is redundant.
The broader sign/lock linearization and complete-call kernel refinement duties
in the earlier reports remain separate and open.

## 3. Source-extracted finite checks

`rx_timeout_check.py` reuses the unchanged lexical extractor in
`correspondence_check.py`. It compiles unchanged full `drive`, `start`, `arm`,
`expired`, `Timeouts::at`, `vote`, row weighting/insertion/clearing, merge,
admission-index/tuple-support routines, timeout selectors, and the complete
post-drive timeout block. Their source coordinates and hashes are in the log.
This is lexical source slicing, not a proof-preserving extraction framework.

Observed with Rust 1.94.0:

- **559,872 merge fixtures:** four signers; rounds 0–2; all 16 retained-PC
  occupancy masks; protected/unprotected local PC subject to OWN occupancy;
  three weight vectors `[1,1,1,1]`, `[3,3,1,1]`, `[1,1,1,7]`; every four-position
  list over absent/current-nil/current-ID/next-round/previous-round/rejected
  alternatives; optional signer alias giving repeated/conflicting signer
  records in separate singleton dense groups. At round zero, previous/current
  alternatives intentionally coincide. Occupancy coverage, alignment and exact
  equality of retained/union weights all PASS.
- Each fixture also executes **merge -> full drive -> post-drive timeout**
  for three PC timer modes (off, active-expired, active-positive), totaling
  **1,679,616 compositions**. Round-zero/off cases enter via PreRound height
  start. The post-drive RX timeout body stages **zero** certificates: PASS.
- **1,916,928 drive fixtures:** same rounds/weights; independent 16 PV/PC
  occupancy masks; nil/uniform-ID/mixed-ID shapes; eight slot/status/VC variants;
  five steps (PreRound restricted to round zero); four timer/startup variants;
  member and observer. They check preserved same-round PC occupancy and row
  alignment, disabled retained-PC timeout at nonterminal exit, and unexpired
  PC timer after round advance. Observed **223,104** round-advanced nonterminal
  exits, **211,503** expired nonterminal exits (with no row quorum), and
  **50,273** nested self-supply calls: PASS. (Re-run for #521 on 2026-12-11.
  The old Indeterminate slot variant is now a stored Invalid with its
  install-time check in flight (`Engine::asking`), which holds the propose
  timeout's nil. That shifts the first two counts from 224,820 and 211,317.) These metadata fixtures include
  unreachable combinations; they are not reachable-state enumeration.
- **343 full-width boundary arithmetic cases** compare checked PC duration
  against `u128` multiply/add, for all base/inc/round triples in
  `{0,1,2,u32::MAX,u64::MAX/3,u64::MAX-1,u64::MAX}`. Successful duration is
  positive whenever increment and round are positive; overflow is Exhausted:
  PASS. The unbounded positivity lemma is separately checked in Lean.
- An intentional **unreachable negative control** sets current OWN but leaves
  its PC column empty. Merge protects the empty column, and RX then adds that
  signer. This confirms the OWN-occupancy premise matters; it is **not** a
  reachable implementation witness or an exploit reproduction.

**Shims:** small in-memory metadata types replace real IDs/signatures/storage;
verification is an explicit authentication bit plus structural signer checks.
Successful descriptor writes simply replace a struct. Emission/request/decision
callbacks do nothing; certificate staging returns metadata. Materialization
inserts the recorded own intent, checking existing OWN content compatibility;
it does not perform cryptography/durable writes. Nested proposal supply uses
its successful Valid/same-VC metadata outcome and recurses into the extracted
drive; it is not the real proposal/body-storage implementation. Jump is not
executed here: fixtures start at the post-jump merge cut. Sparse layouts and
full raw-frame admission remain covered only by the previous separate checks.
The single compiler warning comes from unchanged parenthesized source.

## 4. Reproduction and records

```sh
LOCK=/home/sam/.cache/serenum_release/memory-perf.lock
flock -s -w 120 "$LOCK" timeout 240 sh -c '
  ulimit -v 4194304; python3 tenderlink/formal/rx_timeout_check.py'
LEAN=/var/tmp/d28-unbounded-20261129/tenderlink/formal/results/unbounded-toolchain/lean-4.19.0-linux/bin/lean
flock -s -w 120 "$LOCK" timeout 120 sh -c '
  ulimit -v 4194304; "$1" tenderlink/formal/rx_timeout.lean' sh "$LEAN"
sha256sum -c tenderlink/formal/results/rx-timeout-pins.sha256
```

Final logs: `results/rx-timeout-check-complete.log`,
`results/rx-timeout-lean-integrated.log`; provenance/tool identity:
`results/rx-timeout-provenance.log`. Development failures/intermediate checks
are retained in `results/rx-timeout-development.log`: initial missing harness
alias/type annotation and Lean elaboration/proof-script fixes, not source
counterexamples. No production build or full regression suite was run: only
new formal/check artifacts changed.
