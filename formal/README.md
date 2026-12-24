# Crosslink verification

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

Read [Signing.tla](consensus/spec/Signing.tla) for the six predicates. Run each suite with
Cargo, Python and TLC from the repository root.

```sh
python3 -B formal/tools/verify.py --property P-026 --strict
python3 -B formal/tools/verify.py --property P-068 --strict
```

The [Rust test](../tenderlink/src/engine/tests/signing.rs) covers 84 single-round cases. It combines
prevotes and precommits, block and nil votes, three emission modes and seven restart cases.
It interrupts before or after signing, restarts after publication, or fails a write of
the intent or signed vote. Each failed write either keeps the old bytes or installs the
new bytes. Only the test backend knows which happened. The engine gets the same error.

P-061 checks P-060 in all three emission modes. Give one validator 7 of 10 voting
units and restart it with a pending nil prevote. In one recovery call, it signs that prevote,
which forms a quorum, then signs a nil precommit. Each signature needs its own durable
intent. Skipping the second checkpoint must fail `AuthorizedCalls`. The stronger
[Lean premise](../tenderlink/formal/unbounded_local_refinement.lean) that each checkpoint
corresponds to a legal sequence of voting steps remains open for Rust (P-109).

P-064 adds 18 cases. After a nil prevote at height 4, round 1, the engine advances to
round 2 or height 5. The write succeeds, fails with the old bytes intact, or fails after
installing the new bytes. After restart, delayed prevotes may lead to a new round 1
precommit only if the old bytes survived. TLC checks each fresh vote against every earlier
durable position. The [Lean theorem](../tenderlink/formal/durability_unbounded.lean)
`retired_never_current` establishes the underlying ordering in the abstract model.

P-068 requires the failed engine to stop signing and publishing. The test tries to use
it again, then discards it and reopens storage. If the signed vote survived, the new
engine must reuse it. If only the intent survived, it may sign that same choice.

P-060 checks the saved intent before signing. P-062 checks the intent and signed record
before each handoff to `Sink::send`, including restart, periodic and targeted replays.
P-063 checks the restored choices, signed records and lock. P-026 checks for conflicting
signatures across the restart. The test also tries to override each recovered intent.

The production probes use `SIGNING_TRACE` with a fresh path. The test adds case markers,
decodes the installed bytes and records the votes received by the sink. Use a full
`Signing 3` capture with all 105 cases for `check.py --replay PATH`. Traces use signature digests.
Each history uses one signing key, a fixed roster and simulated atomic storage. The tests
exclude physical disk failures, torn writes, rollback, key replacement and network delivery.
P-059 and P-065 remain open obligations under P-026.

### Atomic checkpoints (P-066)

[AtomicCheckpoint](consensus/spec/Checkpoint.tla) checks the storage guarantee that
P-026 and P-068 assume. After an interrupted write, recovery may return either complete
image. After success, it must return the new one. Run from the repository root with

```sh
python3 -B formal/tools/verify.py --property P-066 --strict
```

The model explores partial writes to two regions and recovery from a previous journal.
The [Zebra test](../zebra-crosslink/zebra-state/src/new_network/signing_image.rs) runs the
real replacement and load functions on simulated files. For each crash, TLC compares
the old, attempted and recovered bytes using IDs assigned by exact byte equality.
The raw image file may be incomplete when the journal can repair it.

To keep a test capture, set `CHECKPOINT_TRACE` to a fresh absolute path and run the
`zebra-state` library test `a_crash_anywhere_leaves_the_old_image_or_the_new_one`
with `CROSSLINK_FUZZ_SEED=342061` and `CROSSLINK_FUZZ_CASES=128`. Replay it with
`python3 -B formal/consensus/checkpoint/check.py --replay PATH`. Only the simulator
emits this trace. These checks assume reliable sync and atomic file creation.

### Image validation (P-067)

[ImageAdmission](consensus/spec/ImageValidation.tla) checks which files the store may
open. A matching journal can repair an interrupted update. If a journal is torn, the
remaining image must pass validation on its own. Only two absent files mean empty.

```sh
python3 -B formal/tools/verify.py --property P-067 --strict
```

The test opens real temporary files and records fixture names and outcomes only.
Set `IMAGE_VALIDATION_TRACE` to a fresh absolute path when running the Zebra library
test `durable_store_reopens_from_the_files` to retain its trace. Replay with
`python3 -B formal/consensus/image_validation/check.py --replay PATH`.

### Storage slots and live references (P-072 and P-073)

Read [Retention.tla](consensus/spec/Retention.tla). `PoolBound` checks fresh allocations.
`LiveBodyAllocation` checks the three callers and requires a free position for each.
An honest proposer using an exclusive key cannot receive its own proposal from the network
while still reserving its bytes. This assumes that published signing state survives restart.
`ReferenceIntegrity` checks each live header, body and certificate against the stored
contents. They share the same trace and command.

```sh
python3 -B formal/tools/verify.py --property P-072 --strict
```

The [Rust tests](../tenderlink/src/engine/tests/retention.rs) cover every assignment of
roles to slots, including synthetic full pools. A separate engine test pauses local
proposal signing after the new body replaces an old one. A delayed decision for the
old proposal must use a separate slot. Recovery must preserve the decided block.
The tests also reopen an older, inconsistent checkpoint in which both roles claim
the same slot. Recovery must reject it, even when the block bytes are identical.

Set `RETENTION_TRACE` to a fresh absolute path for one serial engine or Zebra scenario.
Replay with `python3 -B formal/consensus/retention/check.py --replay PATH`. Retention 3
records the allocation site, positions, counts and digests. Earlier captures lack the caller.
The [Lean proof](../tenderlink/formal/retention_unbounded_pool.lean)
checks the abstract pool separately. The Rust tests check when a slot can be reused.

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

From the repository root, select one property with Python 3.11 or newer.
The [fork choice suites](fork_choice/README.md) each check the model and replay Rust writer
traces. FC-S001 checks F1, FC-S002 checks F2, FC-S003 checks L1, FC-S004 checks L2,
FC-S005 checks L3 and FC-S006 checks the effect of a BFT decision alone. FC-S008 through
FC-S011 check B1 through B4 respectively. FC-S012 checks R1 and FC-S013 checks L4.
FC-S014 and FC-S015 check C1 and C4 in opposite directions.
FC-S016 checks C3 across two node histories. FC-S017 checks C2 by comparing the same
tip change on two nodes holding different TFCs. FC-S018 checks S1 block status against fin.
FC-S019 checks S2 by varying fin while keeping the consensus input fixed.
The TL-S suite IDs end in the corresponding rule number.
TL-S011 checks round synchronisation. TL-V001 checks vote counting and equivocation
on the same frame observations. Its derived bound [P-071](consensus/spec/Voting.tla)
allows one prevote and one precommit per signer in the active tally. Replay checks the
tables before and after each frame. Repeated votes in the frame are allowed. TL-L001 checks
[catch-up to one fixed round](consensus/spec/RoundProgress.tla) under fair service.
Run them independently so a failure of one rule leaves the other results visible.
Use the report to inspect the results in the property browser.

```sh
python3 -B formal/tools/verify.py --property FC-S001 --strict
python3 -B formal/tools/verify.py --property FC-S002 --strict
python3 -B formal/tools/verify.py --property FC-S003 --strict
python3 -B formal/tools/verify.py --property FC-S004 --strict
python3 -B formal/tools/verify.py --property FC-S005 --strict
python3 -B formal/tools/verify.py --property FC-S006 --strict
python3 -B formal/tools/verify.py --property FC-S008 --strict
python3 -B formal/tools/verify.py --property FC-S009 --strict
python3 -B formal/tools/verify.py --property FC-S010 --strict
python3 -B formal/tools/verify.py --property FC-S011 --strict
python3 -B formal/tools/verify.py --property FC-S012 --strict
python3 -B formal/tools/verify.py --property FC-S013 --strict
python3 -B formal/tools/verify.py --property FC-S014 --strict
python3 -B formal/tools/verify.py --property FC-S015 --strict
python3 -B formal/tools/verify.py --property FC-S016 --strict
python3 -B formal/tools/verify.py --property FC-S017 --strict
python3 -B formal/tools/verify.py --property FC-S018 --strict
python3 -B formal/tools/verify.py --property FC-S019 --strict
python3 -B formal/tools/verify.py --property TL-S000 --strict
python3 -B formal/tools/verify.py --property TL-S001 --strict
python3 -B formal/tools/verify.py --property TL-S002 --strict
python3 -B formal/tools/verify.py --property TL-S003 --strict
python3 -B formal/tools/verify.py --property TL-S004 --strict
python3 -B formal/tools/verify.py --property TL-S005 --strict
python3 -B formal/tools/verify.py --property TL-S006 --strict
python3 -B formal/tools/verify.py --property TL-S007 --strict
python3 -B formal/tools/verify.py --property TL-S008 --strict
python3 -B formal/tools/verify.py --property TL-S009 --strict
python3 -B formal/tools/verify.py --property TL-S010 --strict
python3 -B formal/tools/verify.py --property TL-S011 --strict
python3 -B formal/tools/verify.py --property TL-V001 --strict
python3 -B formal/tools/verify.py --property TL-S012 --strict
python3 -B formal/tools/verify.py --property TL-A001 --strict
python3 -B formal/tools/verify.py --property TL-L001 --strict
python3 -B formal/tools/export.py --open --all-reports
```

Omitting `--property` selects the NET-S001 seed retry suite.

```sh
python3 -B formal/tools/verify.py
```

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
| TL-L001 | Temporal model | Two guided endpoints under six schedules | Seven infinite counterexamples |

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
The `output` field points to a directory under
`zebra-crosslink/target/formal-*/` containing logs, scenario inputs, traces and a copy of
the results. The two-node test also stores local test identities there. Git ignores these
generated files.

The JSON records the toolchain, revision, local changes, input digest and whether the
environment supplied a RocksDB library directory. Times include process startup, compilation
and waits for real timeouts. Compare runs on similar hardware with similar cache states.
