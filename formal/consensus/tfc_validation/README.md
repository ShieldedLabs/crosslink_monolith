# Typed TFC validity during snapshot recovery

P-121 checks one missing-snapshot schedule at the typed proposal boundary.
The scene pins one height, one side-branch snapshot and three linked header
tails. Parent certificate, version, namespace and slash-schedule checks are
premises of this slice.

The independent expected outcomes are intrinsic refusal even with no snapshot,
deferral for missing snapshot context, and acceptance or contextual refusal after
the snapshot becomes known. `Validation.tla` enumerates eight combinations of
those three facts and checks the corresponding verdict and missing-block result.
This finite truth table validates the abstract rule. The Rust comparison comes
from the separate node capture.

`ValidationOrder.tla` adds supplied parent-context availability to the abstract
rule, giving sixteen combinations. Intrinsic invalidity always requires a final
refusal. An intrinsically valid tail with unavailable parent context defers, and
the known-parent subset reduces to the existing snapshot rule. A context-first
abstract evaluator is a negative control. These model checks take parent status as an input. The separate runtime
parent-certificate fixture below exercises unavailable parent signatures.

`check.py` joins six ordered Objective probe rows to the candidate manifest and
the harness's completed CHECK_POS outcomes. It verifies exact candidate and
snapshot identities, unchanged chain views across each validation, and exact
NeedsBlock identity. The harness records an accepted by-hash snapshot delivery
between the third and fourth verdicts. Its passing completion record and the
feedback completion marker are both required. Missing or misleading observations
and incorrect abstract verdicts are negative controls.

```sh
python3 -B formal/consensus/tfc_validation/check.py --models
BFT_FEEDBACK_NODE=p121 python3 -B formal/consensus/tfc_validation/check.py --node
python3 -B formal/consensus/tfc_validation/check.py --replay FEEDBACK --log LOG --timing TIMING
```

The model's `request` field means a NeedsBlock outcome. A by-hash reply proves
the snapshot was actually requested and received in this schedule. The isolated raw-host
fixture separately observes the missing-block request map. Trailing bytes,
truncation and a canonically encoded intrinsic failure run before the first
valid request, so deduplication cannot hide a spurious enqueue in that phase.
The same canonical bytes agree with typed validation before and after snapshot
arrival. This host fixture supplies checked ledger and proof-of-work premises. The fixture disables full proof of
work and uses intrinsic target checks and contextual time checks. Full canonical-encoding
coverage, other TFC validity rules, certified
network decision ingress and general liveness remain open.

The embedded Trailing Finality draft says that a TFC that fails a rule on its
own bytes is invalid without waiting for chain data. The typed validator checks
tail length, header linkage and each header's own work before the
parent-certificate check can defer. The snapshot fixture holds parent-certificate validity fixed. The separate
parent-certificate fixture covers deferral and intrinsic tail ordering.
Ordering of the other validity rules remains separate.

The node fixture also passed with recording disabled and with a recorder path
that fails to open. The candidate identities, all selected harness outcomes,
rejection reasons and by-hash delivery agreed across those three runs.
This comparison covers the fixed typed-validation input script.

The parent-certificate fixture uses a bonded roster and two valid certificates
for the same decided parent at different rounds. The proposal initially carries
only the digest of the alternate certificate. Its intrinsically invalid sibling
must be refused while the valid tail reports `CertificateUnproven`. Supplying
the alternate certificate's signatures permits the same valid TFC hash to pass.
The snapshot is already available throughout. Four Objective observations are
compared with the completed harness verdicts by `--parent-node-only`. This slice
covers parent-certificate deferral and intrinsic tail ordering with the fixture's
other validity inputs supplied. Full proof of work and other intrinsic rules
remain separate obligations.

The unsupported-version schedule reuses the parent-certificate fixture with only
the invalid candidate's version changed. An unsupported version is rejected
before parent signatures or snapshot context can defer its verdict. The supported
candidate still defers with missing signatures and passes when they are supplied.
Both four-row runtime captures replay through `ValidationOrderReplay.tla`, using
input premises from the fixture schedule and actual verdicts from the Objective
observations. Run the version schedule with `check.py --version-node-only`.
The pre-fix regression returned `CertificateUnproven` for the unsupported version.
The explicit supported-version check corrects that verdict ordering.

The slash fork schedules exercise an unexpected carried rule with no configured
rule at that height, and a wrong activation value with the exact configured rule
carried. Both failures are permanent before parent signatures arrive. Their
supported counterparts retain the deferral and acceptance schedule. The existing
list comparison and scheduled activation equality run before parent validation.
Parent-relative activation checks use the parent state. Run the new schedules
with `--slashfork-node-only` and `--activation-node-only`; both share the same
four-row order replay and feedback parser as the header and version schedules.

The two-rule case exercises TF2 of the Slash Forks ZIP with two rules at one
BFT height and distinct activation heights. The earlier bound is rejected while
the valid maximum defers and then passes as the alternate parent becomes known.
The fixture reports each candidate's hash, two carried activation heights and
chosen bound. TLC derives the maximum from those heights and checks it alongside
the observed verdict. Two model controls substitute the first height and a value
above both heights into the accepted row. Run
`check.py --scheduled-maximum-node-only --output DIRECTORY` and replay with
`--capture DIRECTORY`.

`check.py --parent-bound-host-only --output DIRECTORY` covers TF2's separate
parent-bound condition with the existing isolated host fixture. The host
validates and stores a parent with bound 300, then validates children carrying
one scheduled rule and the correct maximum for that rule. Their bounds are
150, 300 and 450. The rising case keeps the original configuration. The other
two cases supply the previously decided parent to a different schedule. SF3
and SF4 preclude a later distinct rule at an equal or lower activation height
in a fixed valid schedule. These two fixtures exercise the defensive validator
boundary. The harness records the parent and child hashes and bounds. Replay
matches those hashes to the production Objective verdicts at one snapshot and
checks the child's bound against the resident parent's bound in TLC. Mutating
the parent across either boundary must violate the replay invariant. The
fixture supplies the parent certificate and disables full PoW verification.

`check.py --lean-only` checks the fixed-schedule implication separately. For any
finite SF3/SF4 schedule and any BFT prefix length, `ScheduledBounds.lean`
computes each bound by taking the maximum activation at that height or carrying
forward the previous bound. It proves the result is nondecreasing over any
two prefix lengths. PoW-only rules have no certificate height and do not enter
this calculation. A concrete schedule exercises simultaneous, absent and later
rules. The proof models the ZIP's height fields and the max/carry construction.

The inherited inclusion-bound schedule uses no scheduled slash fork and keeps
all proof-of-work snapshots available. Both an intrinsically valid child with a
wrong inherited bound and its valid counterpart defer while the alternate
parent certificate is unresolved. Supplying the full parent certificate permits
the valid child and permanently refuses the wrong bound. Run
`check.py --inclusion-node-only --output DIRECTORY`; replay retained files with
`--inclusion-node-only --capture DIRECTORY`. Four actual verdicts replay through
the existing order model with parent availability false, false, true, true and
contextual eligibility false, true, true, false. Reader controls check missing
or misleading probe/harness outcomes, and a semantic control rejects acceptance
of the known-parent wrong bound. Parent validity and snapshot availability are
supplied fixture premises; this slice does not cover an unknown snapshot or
general inclusion-bound validity.

The exact header-count schedules separately remove the last header or append a
loaded real successor, producing tails of sigma minus one and sigma plus one.
The long tail remains fully linked; both candidates retain the valid snapshot,
and every required proof-of-work block is already available. Both malformed
counts are intrinsically invalid before unresolved parent signatures can defer
validation. Each four-verdict schedule is refusal, deferral, acceptance and
refusal, reusing the intrinsic branch of the existing order model. Fixture
count metadata is compared with the actual harness/node sigma parameter.
Run `check.py --header-count-node-only --output DIRECTORY`; the `short` and
`long` subdirectories retain their separate captures. Use the same selector
with `--capture DIRECTORY` for replay. Reader controls cover false acceptance,
incorrect deferral, missing verdicts and misleading harness evidence; the
existing ObservedOrder invariant rejects deferring an intrinsically invalid
count. These are exact-count checks with other header-validity premises supplied,
not general tail or proof-of-work validation.

The broken-linkage schedule changes only the last carried header's previous
block reference, preserving the exact header count, first snapshot and parent
history commitment. All snapshots remain available. Run
`check.py --linkage-node-only --output DIRECTORY`, or replay with the same
selector and `--capture DIRECTORY`. Fixture metadata requires the node's sigma
headers and exactly one broken adjacency. It reuses the intrinsic four-verdict
order, reader controls and ObservedOrder semantic control. This checks rejection
before unresolved parent signatures for this one broken link; other linkage
shapes and general header validity remain separate. Full proof of work remains
disabled under the existing fixture premises.

### Citing a TFC at its slash-fork bound

The embedded Slash Forks ZIP's TF4 governs the height at which a PoW block
can first cite a TFC. Run the following command from the repository root.

```sh
python3 -B formal/consensus/tfc_validation/check.py --citation-bound-host-only
```

The host fixture submits a non-null signed pointer to a height-one TFC carrying
one slash fork. The three candidate PoW blocks extend three distinct, held
parents. Admission initially defers all three. Once the TFC is decided, the
same pointer and parent hashes are retried. The block one height below
activation is permanently refused. The block exactly at activation and its
one-height-higher counterpart pass. The fixture passes the actual return value
from `admit_fat_pointer` to the checker alongside the bound read from the
decided TFC. TLC replays all six outcomes and rejects three substituted verdicts.
The separate Lean theorem `citationEligible` proves an exact characterization for any
finite canonical schedule and any prefix length. A PoW height meets the current
bound if and only if it has reached every activation carried by that prefix.
Use `--output DIR` to retain a fresh log and `--capture DIR` to replay it later.

This fixture invokes the PoW pointer admission function directly with a valid
supplied certificate, checkpoint-verified parent blocks and a null parent
citation. It does not drive full PoW block ingestion or public-network delivery.
