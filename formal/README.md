# Crosslink verification

The [ZIP coverage assessment](coverage-assessment.md) maps the five draft ZIPs
to the registry, existing evidence and gaps at recorded revisions. It also
identifies the next bounded validation check.

## Consensus specification

Start with the [shared TLA+ predicates](consensus/spec/Finality.tla) for F1, F2,
L1–L4, B1–B4, R1, C1–C4 and S1–S2. [Voting](consensus/spec/Voting.tla)
covers Rule 11 of the BFT Protocol draft and its vote-counting rules.
[Choices](consensus/spec/Choices.tla) covers the safety conditions for proposals,
prevotes, precommits, locks and decisions under Rules 2–4, 7–8 and 12.
[Timing](consensus/spec/Timing.tla) covers height and round entry, timer starts,
expiry and round skips under Rules 0–1, 5–6 and 9–10.
[Agreement](consensus/spec/Agreement.tla) compares decisions across rounds at one height.
The hierarchy prefixes that draft's rule numbers with `TL`.
List the migrated rules, assumptions and review operators in dependency order without
starting TLC or building a node.

```sh
python3 -B formal/tools/verify.py --list-rules
```

### Signing and recovery (P-026 and P-068)

Read the pass conditions in [Signing.tla](consensus/spec/Signing.tla) and the corresponding
[Rust tests](../tenderlink/src/engine/tests/signing.rs).

```sh
python3 -B formal/tools/verify.py --property P-026 --strict
python3 -B formal/tools/verify.py --property P-068 --strict
```

For manual capture, set `SIGNING_TRACE` and `SIGNING_WITNESS_TRACE` to fresh paths.
Replay all 105 cases with
`python3 -B formal/consensus/signing/check.py --replay TRACE --witness MANIFEST`.
The separate manifest checks completeness even if a checkpoint probe and its adjacent
witness both disappear from the trace.
The tests use one signing key, a fixed roster and simulated atomic storage. Physical disk
failures, torn writes, rollback, key replacement and network delivery are outside their scope.
P-059 and P-065 remain open obligations. P-109 tracks the stronger correspondence between
[legal voting steps](../tenderlink/formal/unbounded_local_refinement.lean) and checkpoints.

### Atomic checkpoints (P-066)

Review [AtomicCheckpoint](consensus/spec/Checkpoint.tla).

```sh
python3 -B formal/tools/verify.py --property P-066 --strict
```

To keep a test capture, set `CHECKPOINT_TRACE` to a fresh absolute path and run the
`zebra-state` library test `a_crash_anywhere_leaves_the_old_image_or_the_new_one`
with `CROSSLINK_FUZZ_SEED=342061` and `CROSSLINK_FUZZ_CASES=128`. Replay it with
`python3 -B formal/consensus/checkpoint/check.py --replay PATH`. Only the simulator
emits this trace. These checks assume reliable sync and atomic file creation.

### Image validation (P-067)

Review [ImageAdmission](consensus/spec/ImageValidation.tla).

```sh
python3 -B formal/tools/verify.py --property P-067 --strict
```

The test opens real temporary files and records fixture names and outcomes only.
Set `IMAGE_VALIDATION_TRACE` to a fresh absolute path when running the Zebra library
test `durable_store_reopens_from_the_files` to retain its trace. Replay with
`python3 -B formal/consensus/image_validation/check.py --replay PATH`.

### Storage slots and live references (P-072 and P-073)

Review [Retention.tla](consensus/spec/Retention.tla) and the
[Rust retention tests](../tenderlink/src/engine/tests/retention.rs).
Both properties share a trace and command.

```sh
python3 -B formal/tools/verify.py --property P-072 --strict
```

Set `RETENTION_TRACE` to a fresh absolute path for one serial engine or Zebra scenario.
Replay with `python3 -B formal/consensus/retention/check.py --replay PATH`. Retention 3
records the allocation site, positions, counts and digests. Earlier captures lack the caller.
The engine audit matches all 637 fixture allocations to the actual ordered returns.
It independently reads the physical copy destination before a replacement header is
installed. It also checks the retained headers and body hashes after publication and
recovery. A separate fixture compares nine actual buffered writes and installs to
their probes. This does not test disk durability at the point of staging. The witnesses must agree with recording
enabled, disabled and failing to open.
The [Lean proof](../tenderlink/formal/retention_unbounded_pool.lean)
checks the abstract pool separately. The Rust tests check when a slot can be reused.

### Decided-chain messages (P-090)

The [wire tests](../zebra-crosslink/zebra-state/src/new_network/bft_sync.rs)
check signed `0x42` fields against an independently assembled two-decision
packet, including the compressed parent certificate. The payload serializers
remain premises of that framing comparison.

The [node fixture](../zebra-crosslink/zebrad/tests/crosslink.rs)
`crosslink_malformed_decided_chain_message_keeps_the_applied_tip` sends a
two-decision message with a trailing byte and a separate truncated message.
Each must cause peer refusal while the exact genesis tip remains applied.
A fresh peer then sends the complete unsolicited message, and the node must
apply both consecutive heights and restore their final tip after an abort.
The synthetic peers enter the production NewNet receive loop. The fixture
covers syntactic message rejection and this next-height admission schedule.

From `zebra-crosslink/`, run the node fixture with

```sh
cargo test -p zebrad --test crosslink crosslink_malformed_decided_chain_message_keeps_the_applied_tip -- --exact --nocapture
```

Set `CROSSLINK_TEST_TIMINGS` to a fresh JSONL path and
`CROSSLINK_TEST_RUN_ID` to a run identity to retain the independent instruction
outcomes, exact tip reads and completion record.

### Live precommit completion through historical recovery (P-086)

The node fixture
`crosslink_live_precommit_is_completed_by_historical_peer_decisions`
first observes a height-1 precommit for the exact live proposal. It leaves the
live decision unavailable, then supplies valid historical decisions through
synthetic peers entering NewNet. A message omitting height 1 leaves both the
engine and applied tip unchanged. The complete three-height message advances
the engine to height 4, and replay and abort/reopen preserve the exact tip.
[Node fixture](../zebra-crosslink/zebrad/tests/crosslink.rs)

A separate sender fixture,
`crosslink_retired_decision_is_served_from_the_archive_after_reopen`,
requests height 1 with the engine at height 4 and compares the complete
outgoing reply to the fixture's height-1 decision before and after reopen.
The observer reads the synthetic peer's output in NewNet. The wire format
has a separate independent comparison under P-090.

These fixtures supply complete archived decisions. The
[handover model](consensus/catchup/RepairDraft.tla) assumes atomic transfer
from live to historical ownership. Proving that the sender stays available
through the transfer, including transport delivery, remains open.

From `zebra-crosslink/`, run

```sh
cargo test -p zebrad --test crosslink crosslink_live_precommit_is_completed_by_historical_peer_decisions -- --exact --nocapture
cargo test -p zebrad --test crosslink crosslink_retired_decision_is_served_from_the_archive_after_reopen -- --exact --nocapture
```

The harness timing capture records the observed precommit, engine positions,
exact applied tips, replay outcomes and passing completion across the restart.

## Browse properties

From the repository root, use Python 3.11+ and Git to export and open a standalone HTML file.

```sh
python3 -B formal/tools/export.py --open
```

Omit `--open` to write `formal/reports/index.html` without launching a browser. Add `--report`
to include the last local run, `--report path/to/results.json` for a specific run, or
`--all-reports` for the latest local run of each property. Evidence reflects the exported
checkout. A different commit, changed inputs or changes during a run mark the result stale.

The exporter joins [properties.toml](properties.toml) and [explainers.toml](explainers.toml)
by property or obligation ID. To add a guide, create a table such as `[P-026]` with an
`explanation`. Optional fields are `example`, `python`, `predicate` and `next`. A reference
such as `Signing predicates#SignOnce` selects an artifact on the parent property and an
operator to extract from its TLA+ source. Use `next` for the next guide’s ID. Python
pseudocode is a reading aid. The TLA+ predicate defines the check.

The [public property browser](https://shieldedlabs.github.io/crosslink_fv_human_reviews/)
is published by [crosslink_fv_human_reviews](https://github.com/ShieldedLabs/crosslink_fv_human_reviews).
The catalogue and generator remain on `dev` here. Its refresh script exports a committed
revision, retains the machine reports with their original provenance and publishes
`site/index.html` on pushes to that repository's `main`. The existing
[ChatGPT mirror](https://crosslink-consensus-rules.charmingblueberry4096.chatgpt.site)
uses the same generated HTML.

Click **Crosslink Rules** and select a node to highlight its prerequisites and
dependents. The overview hides redundant arrows. **Direct links** shows all immediate
connections, including those hidden in the overview. Open the selected rule using the link
below the graph, or browse the table in review order. Each rule links to its
draft ZIP clause, direct prerequisites and dependents. Expand **If … changes** for all affected
suites and commands in dependency order. This follows declared rule dependencies. A change
to shared code or a premise may require more checks. For a derived check without its own
ZIP rule, list the prerequisite rule IDs in `depends_on` directly under `[[property]]`,
as in FC-S006.

Search by ID, name, requirement or check. Filter by property origin. Expand a definition to see
the TLA+ and follow the GitHub link to the source. Export again after changes to refresh the
commit and line numbers. Files with uncommitted changes show local content without a pinned link.
The HTML is ignored by Git. Only following external links requires a network connection.

Edit the [property registry](properties.toml). A `[[candidate]]` has an ID, category, title,
origin, requirement and optional repository-relative source. Candidates await integration in
this workflow even if another project has already checked them. Origin records the basis of the
idea, not the author of the wording or the strength of the evidence. Each correspondence group
also records its own origin.

Use `[[property.obligations]]` or `[[candidate.obligations]]` for supporting requirements
reviewed with their parent. Each has a unique ID, category, title, requirement and optional
source. It inherits the parent’s origin unless it supplies its own. Its ID links to its
explainer or table row and remains searchable.
For an integrated property, set `predicate` to a checked statement in the parent’s
`human_review` section. Leave it out when the obligation is still open.

Use `prerequisites` for design dependencies on other property or obligation IDs, and
`review_with` for related checks. The exporter validates these links and rejects cycles
in prerequisites. Only integrated rules enter the executable rerun graph. A review of a
design leaves both human specification review and evidence review open.

Find the integrated `[[property]]` you care about.
Its `[property.human_review]` section points to the formal statements that define success.

## Two human reviews

For a guided session, ask your agent to use
[crosslink-review](../skills/crosslink-review/SKILL.md). It presents one multiple-choice
question at a time, accepts a custom answer and supports unsure, skip and resume.
The records distinguish intent, ZIP alignment, formal specification and implementation
correspondence. The two walkthroughs below cover the latter two aspects.

Confirmed records live under [reviews/human](../reviews/human/README.md). Each judgement
names its scope and revision. Independent reviewers can disagree, and a change can
invalidate one part of a session while leaving the others useful. Reviewer counts have
no required threshold. Human agreement and machine verification are separate evidence.

### 1. Does the specification express the intended behaviour?

Open **one file**, the `spec` named under `[property.human_review]`. Read the operators in
`statements` and their supporting `definitions`. Keep proof scripts, example policies and
test harnesses in separate files.

Before reading the proof or running tests, pick a case that must pass and a similar one that
must fail. Check both by hand against the formal statements.

For a sorting algorithm, for example, sortedness alone would accept an
implementation that always returns an empty list. Requiring the output to be a
permutation of the input also preserves multiplicities.

### 2. Does the implementation evidence support the claim?

Pick one claim under `property.correspondence` and read its plain-English meaning. The group
lists the files shared by its claims.

1. Find the named `invariant` in the group's `spec`, or in its `model` when no separate spec
   is listed. Check its assumptions against a passing and a failing example.
2. Follow the model and its TLC configurations to see where the predicate is checked.
3. Follow `inspect` to the implementation and tests. In `Label#function`, look up `Label`
   under `property.artifacts` and find `function` in that file. Check that the observation
   really represents the event the property describes.

A `manual` claim goes straight to step 3. The reviewer decides whether the evidence supports
it. See the [node replay walkthrough][node-review] for a worked example.

[node-review]:
  ../zebra-crosslink/peer-networking/formal/seed_networking/README.md#review-node-replay

A successful automated run leaves both human reviews open. Revisit the relevant review when
the intent, assumptions, specification or implementation changes.

## Integrate a property

Add a `[[property]]` entry with a unique ID, title, origin, category, directory, requirement,
assumptions, proof scope and limitations. Put its subsections before the next property.

- **`[property.rule]`** links a migrated consensus property to the `id` in its draft ZIP.
  Set `kind` to describe the statement (for example, `transition` or `invariant`). List
  direct rule IDs in `depends_on` and the names of premises from `[assumption]` in `assumes`.
  The registry expands the named premises alongside any property-specific `assumptions`.
  A review dependency does not imply that the rule has been proved.
- **`[property.human_review]`** names one `spec` relative to the repository root.
  List the pass conditions in `statements` and all supporting names in `definitions`.
  Use an empty definitions list if the statement stands alone. A shared module can serve
  multiple properties. Together their review lists must account for every operator.
- **`[property.correspondence.<group>]`** sets a display `title` and `origin`, and shares
  a model, its configs and an optional spec.
  Paths start at the property directory. Add one `[[property.correspondence.<group>.claims]]`
  entry per TLC check with a unique subordinate ID such as `NET-S001-C01`, its `claim`,
  `invariant` or `temporal` operator and `kind` (`behaviour`, `consistency` or `coverage`).
  Use `inspect` to point to relevant evidence. For `kind = "manual"`, supply `inspect`
  and omit both operator fields.
- **`[property.artifacts]`** maps those labels and other evidence to files. Artifact paths
  and the property directory are relative to the repository root.

The runner currently locates TLA+ operators whose declaration starts in column one with the
name, any parameters and `==` on the same line. It checks paths, IDs, function names and
both directions of the mapping between claims and TLC `INVARIANT` and `PROPERTY` lists,
including the plural forms. A new configuration with either needs a registry entry.
TLC checks the TLA+ itself.

For migrated rules, the registry also checks the unique ZIP label, dependency graph and
named premises. It looks for direct calls to the reviewed statements in both the model
and replay invariants. This structural check cannot establish that the arguments are correct
or that the mathematics agrees with the ZIP. Follow both human reviews above.

Adding a property to the registry does not add executable checks. Wire those into the runner and
update the instructions below. Keep the property guide focused on its specification,
model and evidence.

## Run locally

From the repository root, use Python 3.11 or newer and select a property from
[properties.toml](properties.toml). Each invocation runs one suite. Omitting `--property`
selects NET-S001.

```sh
python3 -B formal/tools/verify.py --property FC-S001 --strict
python3 -B formal/tools/export.py --open --all-reports
```

### Pointer-history probe audit (FC-S021)

```sh
python3 -B formal/tools/verify.py --property FC-S021 --strict
```

The sibling-certificate and restart check compares the pointer-history recorder with
the harness's submitted blocks, actual admission verdicts and state reads. In this
scene the two PoW commitment checks report the same opening before and during
admission. The activation-reserved block has no ZIP 244 opening. The audit checks
which finalized branch supplies the restored frontier, the replay order of its retained
descendants and TFCs, and the block mined after restart. It also checks the exact
certificate identity, signer positions and commitment fields against the recorded leaf.

The genesis and skipped-citation scene also compares the live proposal body to the
decided chain read by the harness. It checks that BFT retains TFC 1 as TFC 2's
predecessor while the PoW branch cites TFC 0 and then TFC 2. The restart joins the
empty frontier to the node's reported finalized tip and compares the recovered PoW
descendants and all three TFCs in order.

The repeated-citation scene checks that the accepted repeat and mined descendant
carry the same certificate. The harness observes both the alternative-signer refusal
and the refusal of a block that omits the retained history root.

Each scene runs with the recorder enabled, disabled and unable to open its destination.
The comparison uses instruction outcomes and state reads and ignores wall-clock timings.
The two restart scenes exercise clean recovery across both recorder lifetimes.
Midstream I/O failures, crash recovery and other callers of the probes remain open.

### Citation probe audit (FC-S020)

```sh
python3 -B formal/tools/verify.py --property FC-S020 --strict
```

The sibling-certificate and restart scene compares citation bindings, contextual
checks, admissions, TFCs and boot tips with the ordered harness evidence from the
pointer-history audit. The existing writer and snapshot joins still check lookup
ownership and candidate observations before TLC replay. The probe controls remove,
duplicate, reorder and substitute citation records. The same scene passes with the
recorders enabled, disabled and unable to open. This audit covers the sibling scene's
admission, live fork choice and clean restart. The other citation scenes retain their
existing trace contracts.

### Standalone checks

From a clean checkout with the required tools on `PATH`, select groups explicitly.
Use `--help` for available groups and repeat `--group` to select several.

```sh
python3 -B formal/tools/run_standalone.py --group admission
python3 -B formal/tools/run_standalone.py --all
```

The standalone runner records results in `formal/reports/standalone.json`.
The `p108` group runs its Python unit tests. Run its Rust, model and runtime-replay
checks using the [P-108 commands](consensus/p108_pilot/README.md#run).
Run the registered property suites separately to obtain their reports.

### Plan reruns

From a clean checkout, print its source identity, then use those values to select reruns.
The planner prints commands for incomplete reports and their executable dependents.
Changed input fingerprints select every affected report. Run the printed commands,
then check report completeness.

Normal planning reuses clean, stable, complete reports when checked inputs match,
and prints their original tested revisions. Use `--exact-revision` for a plan tied
to one commit. `check_reports.py` retains strict revision validation for measurements
and attestations; planning never rewrites report provenance.

```sh
python3 -B formal/tools/plan_reruns.py --show-source
python3 -B formal/tools/plan_reruns.py --source-head COMMIT --source-digest DIGEST
python3 -B formal/tools/check_reports.py
```

Replace `COMMIT` and `DIGEST` with the full values printed by `--show-source`.
Use `--run` to execute the plan and `--full` to run all suites in the batch.
Both accept repeated `--property` filters and use the current clean source
identity by default. Use `--help` for report selection and output options.

### Prerequisites

All properties require Git and TLC. On Nix, the `tlaplus` package provides TLC 2.19.
The fork choice fast tier needs only these tools and Python. The extensive tier for F1, F2
and L1 also requires Rust. Medium and full fork choice runs and all NET-S001 runs require
Cargo, rustc and IPv6 UDP loopback. Cargo resolves build dependencies during the run.
Tenderlink uses the same prerequisites for its Rust checks. Set `TENDERLINK_TARGET_DIR`
to give its standalone engine tests a separate Cargo target directory.
TL-A001 uses in-memory engines. Its extensive tier also requires Lean 4 on the PATH.
With elan, select the tested version with `ELAN_TOOLCHAIN=leanprover/lean4:v4.35.0`.

On Linux, the NET-S001 medium and full runs also require rootless user and network namespaces,
`ip` and `unshare`, and the two-node test runs only in an isolated network namespace. On
Windows, which has no such namespace, its two nodes run on the host network.

Set `FORMAL_CARGO_PROFILE` to build with a Cargo profile other than the default one. A
workspace that does not define that profile builds with `release`.

Set `FORMAL_CANONICAL_TARGETS=1` to resolve Cargo's selected existing target directory through
symlinks at execution time, reducing native cache misses from different path spellings.
Cargo configuration, environment and explicit `--target-dir` still select the same
physical directory. Missing or invalid directories, unfamiliar commands and failed
metadata queries pass through unchanged. The adapter does not clean or refresh artifacts.

On Linux, optional `ccache` can reuse C/C++ compilation across Cargo feature graphs.
Use the same build environment for prebuilds and checks, and your intended C/C++ compilers:

```sh
CCACHE_DIR="$PWD/zebra-crosslink/target/formal-ccache" CCACHE_MAXSIZE=2G \
CCACHE_COMPILERCHECK=content CCACHE_SLOPPINESS= CC="ccache cc" CXX="ccache c++" \
FORMAL_CARGO_PROFILE=ci-test python3 -B formal/tools/verify.py --property FC-S011 --strict
```

Keep compiler checks enabled; do not ignore compiler flags or headers, or manually share
RocksDB libraries between build graphs. Cached compilation does not replace any checks.

On Windows, `tlc` is a `tlc.cmd` on the `PATH` that starts `tlc2.TLC` from `tla2tools.jar`.
`pherify.bat`, in the repository root, takes the same options as `verify.py` and runs it with
the build settings of `phuild.bat`, so the two share one build directory.

The runner checks prerequisites before creating a run directory. It lists missing or
unusable tools together and exits with status 2 on a setup failure, even in advisory mode.
To check setup without starting tests, run either command below.

```sh
python3 -B formal/tools/verify.py --check-prerequisites
python3 -B formal/tools/verify.py --check-prerequisites --tier fast
```

### Select a tier

| Tenderlink | Fast | Medium | Extensive |
| --- | --- | --- | --- |
| TL-S000 | Height initialization | Roster and clock traces | Imported decisions and corruptions |
| TL-S001, TL-S005–006, TL-S009–010 | Rounds and timers | Zebra timer traces | Engine clocks and corruptions |
| TL-S002–004, TL-S007–008, TL-S012 | Independent choices | Zebra scenarios | Engine replay and corruptions |
| TL-S011 | Weighted jumps and witnesses | Four Zebra jump replays | Engine jumps and corruptions |
| TL-V001 | P-071, vote replacement and quorum boundaries | Four Zebra tally replays | Engine tallies and corruptions |
| TL-A001 | Three rounds and quorum boundaries | Three engines and five corruptions | Lean replay and seven invalid histories |
| P-026 | Vote pairs and checkpoints | 105 restart histories | Ten corruptions and missing probes |
| P-066 | Two-region journal | Zebra crash simulation | Three bad recoveries and incomplete traces |
| P-067 | 32 admission cases | 14 file fixtures | Four incorrect outcomes and missing observations |
| P-068 | Four-event histories | 60 failed writes | Two forbidden actions and missing probes |
| P-072, P-073 | 781 allocation and reference cases | Four Zebra scenarios | Engine replay and twelve corruptions |
| TL-L001 | Temporal model | Two guided endpoints under eight schedules | Seven infinite counterexamples |

TL-S006 exercises [both deadlines](../tenderlink/src/engine/tests/rounds.rs) with a
complete proposal awaiting its first validation. Expiry requires a nil prevote even
if the host approves one millisecond later. See [the timing argument](../tenderlink/PROOF.md).

To replay one uninterrupted engine, set `ROUND_TRACE` to an unused file and run
`python3 -B formal/consensus/rounds/check.py --replay /path/to/trace`.
For Rule 0, record `BFT_ROSTER_TRACE` in that same Zebra run and supply it with
`--roster /path/to/roster`. The checker joins each height to the previous decision
and the live voting roster. It collapses identical timer observations from idle polls.

TLC stores signed 32-bit integers. For large rosters, [power.py](consensus/power.py)
first divides by the common factor. If that still overflows, it tries smaller weights
and exhaustively checks both strict thresholds on every subset (up to 16 seats).
It rejects unsupported inputs. The separate vote tally uses four 16-bit columns to
check the original 64-bit totals. Lean and the roster check use the original weights.

TL-A001 uses three correct engines in one process, with a fourth seat free to
equivocate. It matches counted votes to earlier signatures, then checks the local
choices and the possible quorums across engines. The [Lean replay theorem](../tenderlink/formal/signed_replay.lean)
shows that accepted histories satisfy [weighted agreement](../tenderlink/formal/unbounded_protocol.lean).
The decoder and capture completeness remain review obligations. For a single height with
all correct engines recorded in order and only seat 0 scripted, run
`python3 -B formal/consensus/agreement/check.py --replay /path/to/trace --faulty 0`.
An isolated node capture cannot supply the other signers' histories.

TL-L001 checks both a direct jump and entry through the previous round's precommit
timer. Inspect the fairness clauses in [Pull.tla](consensus/catchup/Pull.tla).
The model allows any finite delay. The [service argument](../tenderlink/PROOF.md)
requires bounded delivery and processing. The Rust tests inject messages at the
transport boundary and check timer expiry separately from frame replay.

To share one set of captures across all six choice checks, run
`python3 -B formal/consensus/choices/check.py --node`. This shortcut leaves the
per-property reports unchanged. To inspect a fresh, uninterrupted engine run, set
`CHOICE_TRACE` to an unused file path in the node's environment, then run
`python3 -B formal/consensus/choices/check.py --replay /path/to/trace`. The adapter
expects a single writer and complete calls. A crash, signing interruption or a trace
that starts during recovery can split an intent from its signature. Use a separate
capture for each node. The format contains vote and proposal IDs, signer positions,
weights and decisions. Keep captures local.

The local proposal audit matches `Proposed` to the actual retained header and body in
fresh and same-body reproposal fixtures. It checks that the same header reaches the sink
and that the observations agree with tracing on, off and failing to open.
The proof audit matches verified groups to the fixture's ordered inputs and observes the
engine's actual justification and prevote. A `Proof` row can name an unrelated group.
`Choice 2` records the verified group, roster weights, locally unrefused votes and
remaining quorum. The refusal audit checks quorum loss, surviving quorum and competing
groups using rotated hot keys. `Choice 1` captures lack local refusal evidence.
A separate process reopens a serialized checkpoint in Propose. Its fresh capture
starts at the verified proof and matches the signed vote actually emitted.
The late-approval audit compares the recorded lock, valid proposal and nil precommit
intent with retained descriptor reads. The veto control must emit no such change.
The replacement audit checks the descriptor at lock adoption and the physical slot
before and after reuse. The previously valid proposal stays in its own slot.

The checks distinguish a proposal's validity from the host's willingness to vote.
The latter may change. Each positive answer must authorize that exact proposal.
A decision requires a valid body and precommit certificate, independent of the voting
policy. Rule 7 follows the replacement rule and the [Lean transitions](../tenderlink/formal/unbounded_protocol.lean)
when a node prevotes one value and later precommits another in the same round.
Review this against the draft's separate one-value sentence.

Use `--tier` to select checks within a property. For F1, F2 and L1, use these tiers.

| Option | Checks |
| --- | --- |
| `--tier fast` | Two bounded fork models, coverage witnesses and deliberate violations |
| `--tier medium` | Recorder, three binary scenarios, trace contracts, replay regressions and TLC |
| `--tier extensive` | Four source mutations of the Rust recorder in disposable copies |
| `--tier all` | Default. Run every group, ending with replay of the three writer traces. |

L1 also replays the two BFT conflict scenarios. These check the marker on the admission that
exceeds the reorganization limit and on later admissions, including after a restart.

See [Capture and replay](fork_choice/README.md#capture-and-replay) for standalone node traces.

For [FC-S004 · L2](fork_choice/README.md#durable-local-finality), `fast` checks the crash model
and five faulty variants. The `extensive` tier tests trace validation and replay with deliberate
corruptions. The `medium` tier runs the node across an abort and a normal exit, checks the
observations against the test log and replays them in TLC. Only the full durability replay
checks the ordering required for machine failure. The process-only diagnostic is weaker.
The default `all` tier runs all three groups.

For [FC-S005 · L3](fork_choice/README.md#local-finality-at-activation), `fast` checks activation
and four faulty policies. The `extensive` tier tests replay and the trace contract. The `medium`
tier runs a node from genesis, reads the network heights from the harness and replays the
writer trace in TLC. The default `all` tier runs all three groups.

For [FC-S006 · Decision independence](fork_choice/README.md#decision-independence), `fast`
checks both branches and three faulty policies. The `extensive` tier corrupts decision traces
and tests the harness comparison. The `medium` tier checks the recorder and replays two node
scenarios in TLC. The default `all` tier runs all three groups.

For [FC-S008 · B1](fork_choice/README.md#bft-final-snapshot), `fast` checks the model and five
faulty policies. The `extensive` tier checks replay and the harness contract. The `medium` tier
checks the recorder and replays bootstrap, competing branches, ordinary restarts and restart
after dropping BFT. The default `all` tier runs all three groups.

For [B2–B4](fork_choice/README.md#when-the-decided-branch-loses), `fast` checks the bounded
models and deliberate faults. The `extensive` tier corrupts individual observations. The
`medium` tier replays three node histories and compares them with the test harness.
B4 also replays a live signing round and tests stopping during signing, recovery and handoff.

For [FC-S012 · R1](fork_choice/README.md#reorganization-below-the-decided-snapshot), `fast`
checks both branch switches and three faults. The `extensive` tier corrupts replay inputs.
The `medium` tier asks the live host to propose before, during and after the reorganization,
compares the trace with the harness and replays it in TLC.

For [FC-S013 · L4](fork_choice/README.md#batched-local-finality), `fast` checks equivalence
and two violations of Extension. The `extensive` tier tests batch boundaries and corrupt
observations. The `medium` tier pairs the writer and BFT traces from four Zebra scenarios.

For [C1 and C4](fork_choice/README.md#ancestry-in-both-directions), `fast` checks a forked
tree and deliberately faulty ordering rules. The `extensive` tier corrupts both histories.
The `medium` tier checks live validation and publication against the harness and replays
the accepted paths in TLC.

For [C2](fork_choice/README.md#local-finality-with-different-tfc-holdings), `fast` compares
L1 updates under two sibling decisions. The `extensive` tier checks input mismatches
and conflicting results. The `medium` tier verifies that two Zebra runs cite the same
parent TFC and replays their last tip changes in TLC.

For [C3](fork_choice/README.md#local-finality-under-conflicting-tfcs), `fast` checks
a two-node model and two faulty finality policies. The `extensive` tier tests conflicts
across different times and failures of the PoW premise. The `medium` tier replays two
isolated Zebra runs with conflicting TFCs.

For [S1](fork_choice/README.md#block-status-and-local-finality), `fast` checks both PoW
branches, unknown blocks and each marker height. The `extensive` tier mutates answers.
The `medium` tier joins Zebra's status responses to the writer's ancestry trace.

For [S2](fork_choice/README.md#consensus-independence), `fast` compares pairs of markers
and runs the roster and ledger models. The `medium` tier replays fresh node traces and
checks mutations. The `extensive` tier tests the trace contracts and pairing assumptions.

The table below covers
[NET-S001](../zebra-crosslink/peer-networking/formal/seed_networking/README.md)
and related networking regressions.

| Option | Checks |
| --- | --- |
| `--tier fast` | Registry tests, TLC, trace regressions, Rust tests and virtual schedules |
| `--tier medium` | A node build, loopback packets and a two-node regtest with TLC replay |
| `--tier extensive` | Generate fresh inputs, then run a baseline and each mutation |
| `--tier all` | Default. Run all groups serially with one shared set of generated inputs. |

### Results and exit status

The runner continues independent checks after failures. By default it reports failed checks
without failing the command. Use `--strict` for a nonzero exit on a failed check. Invalid
registry entries and runner errors always fail. No CI workflow runs the suite.

The runner prints each result and timing, then saves the latest run in
`formal/reports/results.json` and a copy in `formal/reports/<property-id>.json`.
The `output` field points to a retained directory under
[formal/evidence/runs/](evidence/README.md) containing logs, suite-generated inputs,
traces and a copy of the results. Older reports can still reference build directories. The two-node test also stores local test identities there. Git ignores these
generated files.

The JSON records resolved Cargo and rustc versions in the root, Zebra and Tenderlink
directories, including any `RUSTUP_TOOLCHAIN` override; these snapshots do not identify
the compiler of cached binaries or imply every context was used. It also records the
revision, local changes, input digest and whether the environment supplied a RocksDB
library directory. Times include process startup, compilation
and waits for real timeouts. Compare runs on similar hardware with similar cache states.
